//! Walks: what other programs see.
use super::*;

/// Presses a key with these modifiers.
fn chord(w: &mut Walk, key: char, m: Modifiers) {
    w.events(&[E::Modifiers(m), E::Key(Key::Char(key))]);
    w.events(&[E::Modifiers(Modifiers::default())]);
}
/// The songs that come, by their names.
fn coming(w: &Walk) -> Vec<String> {
    w.desk_ref().audio.upcoming.iter().map(|i| i.track.title.clone()).collect()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_key_likes_the_song_and_another_one_queues() {
    let like = Modifiers { alt: true, shift: true, ..Default::default() };
    let queue = Modifiers { shift: true, ..Default::default() };
    for (skin, tag) in skins() {
        let shot = |s: &str| format!("58-{tag}-{s}");
        let (mut w, songs) = kitchen(skin, NORMAL, true).await;
        w.go(Route::item(LIKED)).await;
        w.go(list("m_kitchen")).await;
        w.wait().await;
        let song = w.desk().audio.now_playing.clone().expect("a song");
        let was = w.desk().saved(&song.uri);
        chord(&mut w, 'b', like);
        w.frames(30);
        assert_ne!(w.desk().saved(&song.uri), was, "{tag}: the key does nothing");
        w.save(&shot("1-liked"));
        chord(&mut w, 'b', like);
        w.frames(30);
        assert_eq!(w.desk().saved(&song.uri), was, "{tag}: and does not take it back");

        // In another window it never takes a like away, and the system answers.
        w.desk().v.behind = true;
        let Walk { app, host, .. } = &mut w;
        for _ in 0..2 {
            app.0.like_playing(&mut host.ctx, false);
            app.0.finish_behind(&mut host.ctx, true);
        }
        assert!(w.desk().saved(&song.uri), "{tag}");
        let said: Vec<_> = w.desk().v.notes.drain(..).collect();
        assert!(said.iter().all(|n| n.0 == song.title), "{tag}: {said:?}");
        assert_eq!(said.last().map(|n| n.1.as_str()), Some("Already in Liked Songs"));
        assert_eq!(said.len(), 2, "{tag}: one for each press");
        // Pressed while another edit is saved, it waits.
        w.desk().v.edits_are_saved = false;
        let Walk { app, host, .. } = &mut w;
        app.0.change(&mut host.ctx, changes::Change::Like(song.clone(), false));
        app.0.v.edits_are_saved = true;
        app.0.like_playing(&mut host.ctx, false);
        assert!(!app.0.saved(&song.uri) && app.0.v.notes.is_empty());
        app.0.finish_change(&mut host.ctx, Ok(None));
        app.0.finish_behind(&mut host.ctx, true);
        assert!(w.desk().saved(&song.uri) && w.desk().v.notes.len() == 1, "{tag}: it was forgotten");
        w.desk().v.behind = false;
        w.wait().await;

        // The song below the pointer, then those that are selected.
        let before = coming(&w);
        let row = song_row(&w, &songs[2]);
        w.at(vec2(row.left() + 300., row.center().y));
        w.frames(12);
        chord(&mut w, 'q', queue);
        w.strip(&shot("2-flies"), Rect { min: vec2(row.left(), 0.), max: w.host.ctx.screen.max }, 40, 4);
        w.wait().await;
        assert_eq!(coming(&w).iter().filter(|t| **t == songs[2]).count(), before.iter().filter(|t| **t == songs[2]).count() + 1, "{tag}: it is not in the queue");
        w.save(&shot("3-queued"));
        choose(&mut w, &songs, &[4, 1]);
        w.wait().await;
        w.save(&shot("4-selected"));
        let before = coming(&w).len();
        chord(&mut w, 'q', queue);
        w.frames(8);
        w.save(&shot("5-several"));
        w.wait().await;
        let now = coming(&w);
        assert_eq!(now.len(), before + 2, "{tag}");
        let place = |t: &String| now.iter().position(|n| n == t).expect("in the queue");
        assert!(place(&songs[1]) < place(&songs[4]), "{tag}: they keep the order of the list");
        assert!(!w.desk().v.selecting, "{tag}: they are still selected");
        // The bar has it as a button too.
        choose(&mut w, &songs, &[3]);
        w.wait().await;
        let before = coming(&w).len();
        let button = w.host.ctx.access_nodes().iter().filter(|n| n.label == "Add to queue").map(|n| n.rect.center()).last().expect("a button in the bar");
        w.press(button);
        w.wait().await;
        assert_eq!(coming(&w).len(), before + 1, "{tag}: the button does nothing");

        // With the keyboard on a row, the pointer does not count.
        let row = song_row(&w, &songs[0]);
        w.at(vec2(2., 2.));
        for _ in 0..200 {
            w.tap(Key::Tab);
            w.frames(1);
            if w.desk_ref().v.key_row.is_some_and(|r| r.0 == w.host.ctx.frame && row.contains(r.1)) {
                break;
            }
        }
        let before = coming(&w).iter().filter(|t| **t == songs[0]).count();
        chord(&mut w, 'q', queue);
        w.wait().await;
        w.save(&shot("6-keyboard"));
        assert_eq!(coming(&w).iter().filter(|t| **t == songs[0]).count(), before + 1, "{tag}: the row with the ring");
        // Next to all songs it says what to do.
        w.go(Route::Settings).await;
        w.at(vec2(2., 2.));
        w.wait().await;
        let before = coming(&w).len();
        chord(&mut w, 'q', queue);
        w.frames(20);
        w.save(&shot("7-nothing"));
        assert_eq!(coming(&w).len(), before, "{tag}");
    }
}
