//! Walks: looking after playlists.
use super::*;
use rust_glass::context::HostCommand;

/// The text that was put on the clipboard last.
fn clipboard(w: &Walk) -> String {
    w.host.ctx.host_commands.iter().rev().find_map(|c| if let HostCommand::Copy(s) = c { Some(s.clone()) } else { None }).unwrap_or_default()
}
/// Presses the keys for pasting as a window does, which sends the text along.
fn paste(w: &mut Walk, text: &str) {
    w.events(&[E::Modifiers(Modifiers { ctrl: true, command: true, ..Default::default() }), E::Paste(text.into()), E::Key(Key::Char('v')), E::Modifiers(Modifiers::default())]);
}
/// Selects these songs, which may be further down on the page.
async fn select(w: &mut Walk, songs: &[String], n: &[usize]) {
    for n in n {
        if w.size.1 < 700 {
            w.scroll_to(&songs[*n], 300.).await
        }
        choose(w, songs, &[*n])
    }
}
/// Whether a note with these words is on the screen.
fn says(w: &Walk, words: &str) -> bool {
    w.host.ctx.toast_texts().any(|t| t.contains(words))
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn songs_are_copied_cut_and_pasted() {
    for (skin, tag) in skins() {
        for size in [NORMAL, SMALL] {
            let small = size == SMALL;
            let (mut w, songs) = kitchen(skin, size, false).await;
            let shot = |s: &str| format!("105-clips-{tag}{}-{s}", if small { "-small" } else { "" });
            let road = titles(&mut w, "m_road");
            let new: Vec<usize> = (0..songs.len()).filter(|n| !road.contains(&songs[*n])).take(2).collect();
            select(&mut w, &songs, &new).await;
            control(&mut w, 'c');
            for n in 1..=24 {
                w.frames(1);
                if [4, 8, 14, 24].contains(&n) {
                    w.save(&shot(&format!("copy-{n:02}")))
                }
            }
            let text = clipboard(&w);
            assert_eq!(text.lines().count(), 2, "{tag}: {text}");
            assert!(text.lines().all(|l| l.starts_with("https://open.spotify.com/track/")), "{tag}: {text}");
            assert_eq!(w.desk().v.selected_tracks.len(), 2, "{tag}: they stay selected");
            w.tap(Key::Escape);
            w.frames(60);

            // Into the other list, whose page goes to them.
            w.go(list("m_road")).await;
            paste(&mut w, &text);
            for n in 1..=40 {
                w.frames(1);
                if [6, 14, 24, 40].contains(&n) {
                    w.save(&shot(&format!("paste-{n:02}")))
                }
            }
            let now = titles(&mut w, "m_road");
            assert_eq!(now[..road.len()], road, "{tag}");
            assert_eq!(now[road.len()..], [songs[new[0]].clone(), songs[new[1]].clone()], "{tag}: they are at the end");
            w.frames(60);
            assert!(w.node(&songs[new[0]]).is_some(), "{tag}: the page went to them");
            // The same again is asked about first.
            paste(&mut w, &text);
            w.frames(30);
            assert!(matches!(w.desk().v.menu, Some(menus::Menu::Again(_))), "{tag}");
            w.click("Cancel");
            w.frames(40);
            control(&mut w, 'z');
            w.frames(60);
            assert_eq!(titles(&mut w, "m_road"), road, "{tag}: taken back");

            // Songs that nobody here knows are looked up.
            let stranger = {
                let pages = &w.desk().pages;
                let here = |uri: &str| pages.values().any(|p| matches!(p.as_ref(), Page::List(l) if l.tracks.iter().any(|t| t.uri == uri)));
                fixture::all_tracks().into_iter().find(|t| !here(&t.uri)).expect("a song that is in no list")
            };
            paste(&mut w, &format!("my list: spotify:track:nobody {}?si=x and more", menus::web_link(&stranger.uri)));
            w.frames(20);
            assert!(says(&w, "Looking up the songs"), "{tag}");
            w.wait().await;
            w.frames(30);
            assert_eq!(titles(&mut w, "m_road").last(), Some(&stranger.title), "{tag}: the one that there is");
            // Neither other words nor the list of somebody else take anything.
            paste(&mut w, "hello");
            w.frames(20);
            assert!(says(&w, "There are no links to songs on the clipboard"), "{tag}");
            w.go(list("m_rain")).await;
            let theirs = titles(&mut w, "m_rain");
            paste(&mut w, &text);
            w.frames(20);
            assert!(says(&w, "Open one of your playlists"), "{tag}");
            assert_eq!(titles(&mut w, "m_rain"), theirs, "{tag}");
            // Cutting there copies only.
            select(&mut w, &theirs, &[0]).await;
            control(&mut w, 'x');
            w.frames(30);
            assert_eq!((clipboard(&w).lines().count(), titles(&mut w, "m_rain")), (1, theirs), "{tag}");

            // Cutting takes them away and back.
            w.go(list("m_kitchen")).await;
            let songs = titles(&mut w, "m_kitchen");
            select(&mut w, &songs, &[0, 2]).await;
            control(&mut w, 'x');
            w.frames(8);
            w.save(&shot("cut"));
            w.frames(50);
            assert_eq!(clipboard(&w).lines().count(), 2, "{tag}");
            assert_eq!(titles(&mut w, "m_kitchen").len(), songs.len() - 2, "{tag}");
            if small {
                continue;
            }
            // From the menu of the list, where the clipboard is asked for first.
            w.right_press(w.top("Kitchen radio"));
            w.frames(40);
            w.click("Playlist tools");
            w.frames(40);
            w.save(&shot("menu"));
            w.click("Paste 2 songs");
            w.frames(1);
            assert!(w.host.ctx.host_commands.iter().any(|c| matches!(c, HostCommand::Paste)), "{tag}");
            let text = clipboard(&w);
            w.events(&[E::Paste(text)]);
            w.frames(60);
            assert_eq!(titles(&mut w, "m_kitchen").len(), songs.len(), "{tag}: pasted from the menu");
        }
    }
    css::set_skin(Skin::Glass);
}

/// Lets the program look through the playlists and write them into a folder that only this walk has.
fn keeps(w: &mut Walk, name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rustify-walk-{name}-{}", std::process::id()));
    w.desk().v.keep.dir = Some(dir.clone());
    w.desk().v.keep.on = true;
    w.frames(2);
    dir
}
/// Opens the list of the playlists that have a song, from the menu of the song.
fn held(w: &mut Walk) {
    let entry = |n: &&Node| n.label.starts_with("In ") && (n.label.ends_with(" playlist") || n.label.ends_with(" playlists"));
    let at = w.host.ctx.access_nodes().iter().rev().find(entry).map(|n| n.rect.center());
    w.press(at.expect("the entry"));
    w.frames(24)
}
/// Waits until all playlists were looked through.
async fn looked(w: &mut Walk) {
    let start = Instant::now();
    while w.desk().lists_missing() {
        w.frames(2);
        tokio::time::sleep(Duration::from_millis(15)).await;
        assert!(start.elapsed().as_secs() < 20, "still looking through the playlists")
    }
    w.frames(30)
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_song_tells_which_playlists_have_it() {
    for (skin, tag) in skins() {
        for size in [NORMAL, SMALL] {
            let small = size == SMALL;
            let tag = format!("{tag}{}", if small { "-small" } else { "" });
            let shot = |s: &str| format!("106-lists-{tag}-{s}");
            let mut w = Walk::new(size).await;
            w.app.0.set_skin(&mut w.host.ctx, skin);
            let dir = keeps(&mut w, &tag);
            w.desk().v.edits_are_saved = true;
            w.go(list("m_road")).await;
            let road = titles(&mut w, "m_road");
            // The next time it is not known yet.
            w.desk().pages.remove(&list("m_road"));
            w.desk().v.keep.forget("spotify:playlist:m_road");
            w.go(list("m_kitchen")).await;
            let songs = titles(&mut w, "m_kitchen");
            let at = songs.iter().position(|s| road.contains(s)).expect("a song in both");
            let song = songs[at].clone();
            let uri = fixture::all_tracks().into_iter().find(|t| t.title == song).expect("the song").uri;
            w.scroll_to(&song, 260.).await;
            w.right_press(w.top(&song));
            w.frames(40);
            // The one that is open is known already, and the others are looked through now.
            held(&mut w);
            assert!(w.desk().lists_missing(), "{tag}");
            w.save(&shot("looks"));
            looked(&mut w).await;
            let road = w.find("Дорога домой").unwrap_or_else(|| panic!("{tag}: the other playlist"));
            w.at(road);
            w.frames(20);
            w.save(&shot("menu"));
            w.press(road);
            w.wait().await;
            assert_eq!(w.uri(), "spotify:playlist:m_road", "{tag}");
            assert!(w.node(&song).is_some(), "{tag}: the page is at the song");
            w.save(&shot("there"));

            // Out of the other one from here, which is not even open, and back in.
            w.desk().pages.remove(&list("m_kitchen"));
            w.right_press(w.find(&song).expect("the song"));
            w.frames(40);
            held(&mut w);
            let mut kitchen = w.find("Kitchen radio").expect("the playlist in the menu");
            w.at(kitchen);
            w.frames(20);
            let out = w.host.ctx.access_nodes().iter().rev().find(|n| n.label == "Remove from playlist" && (n.rect.center().y - kitchen.y).abs() < 9.).map(|n| n.rect.center());
            kitchen = out.expect("the way out of it");
            w.press(kitchen);
            w.wait().await;
            assert!(!titles(&mut w, "m_kitchen").contains(&song), "{tag}: taken out");
            assert!(!w.desk().lists_with(&uri).iter().any(|l| l.0 == "spotify:playlist:m_kitchen"), "{tag}: the menu knows");
            control(&mut w, 'z');
            w.frames(60);
            assert_eq!(titles(&mut w, "m_kitchen"), songs, "{tag}: back in it");
            assert!(w.desk().lists_with(&uri).iter().any(|l| l.0 == "spotify:playlist:m_kitchen"), "{tag}");

            // As a column, which leaves out the list that is open.
            w.scroll_up().await;
            w.desk().extra.columns[0].toggle(crate::columns::Column::Lists, false);
            w.frames(8);
            w.save(&shot("comes"));
            w.frames(60);
            w.save(&shot("column"));
            let (n, names) = w.desk().labels(&uri);
            assert!(n >= 1 && names.contains("Kitchen radio") && !names.contains("Дорога домой"), "{tag}: {names}");
            drop(w);

            // The next time all of that is in the files, and nothing has to be asked for.
            let mut w = Walk::new(size).await;
            assert!(!w.desk().lists_with(&uri).iter().any(|l| l.0.contains("m_road")), "{tag}");
            keeps(&mut w, &tag);
            let start = Instant::now();
            while w.desk().lists_with(&uri).len() < 2 && start.elapsed().as_secs() < 5 {
                w.frames(1);
                tokio::time::sleep(Duration::from_millis(5)).await
            }
            assert!(!w.desk().lists_missing(), "{tag}: all of them were read");
            drop(w);
            let _ = std::fs::remove_dir_all(dir);
        }
    }
    css::set_skin(Skin::Glass);
}
