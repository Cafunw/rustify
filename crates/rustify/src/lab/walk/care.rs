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
            w.right_press(w.song_at(&song));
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

/// Opens an entry of the menu about the songs of a playlist, from the library.
fn tool(w: &mut Walk, name: &str, entry: &str) {
    w.right_press(w.top(name));
    w.frames(40);
    w.click("Playlist tools");
    w.frames(40);
    w.click(entry);
}
/// Waits until the file of a playlist says something.
async fn written(w: &mut Walk, dir: &std::path::Path, uri: &str, is: impl Fn(&crate::keep::Kept) -> bool) -> crate::keep::Kept {
    let start = Instant::now();
    loop {
        if let Some(kept) = crate::keep::read(dir, uri).filter(&is) {
            return kept;
        }
        w.frames(1);
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(start.elapsed().as_secs() < 10, "the file of {uri}")
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_playlist_goes_back_to_an_earlier_version() {
    for (skin, tag) in skins() {
        for size in [NORMAL, SMALL] {
            let small = size == SMALL;
            let tag = format!("{tag}{}", if small { "-small" } else { "" });
            let shot = |s: &str| format!("107-versions-{tag}-{s}");
            let mut w = Walk::new(size).await;
            w.app.0.set_skin(&mut w.host.ctx, skin);
            w.desk().v.edits_are_saved = true;
            let dir = keeps(&mut w, &format!("versions-{tag}"));
            w.go(list("m_kitchen")).await;
            let songs = titles(&mut w, "m_kitchen");
            const KITCHEN: &str = "spotify:playlist:m_kitchen";
            let mut kept = written(&mut w, &dir, KITCHEN, |k| k.versions.len() == 1).await;
            // Nothing to go back to yet.
            w.desk().ask_kept(KITCHEN);
            let open = |w: &mut Walk| {
                if small {
                    let Demo(desk, ..) = &mut w.app;
                    desk.open_versions(&mut w.host.ctx, KITCHEN, "Kitchen radio")
                } else {
                    tool(w, "Kitchen radio", "Earlier versions")
                }
                w.frames(2)
            };
            open(&mut w);
            w.wait().await;
            assert!(w.find("Restore this version").is_none(), "{tag}");
            w.save(&shot("none"));
            w.tap(Key::Escape);
            w.frames(40);
            assert!(w.desk().v.sheet.is_none(), "{tag}: closed");

            // As if this had gone on for some weeks.
            let day = 86_400;
            let now = kept.versions[0].clone();
            let mut before = |days: u64, rows: Vec<u32>| {
                let at = now.from - days * day - 7 * 60;
                kept.versions.insert(kept.versions.len() - 1, crate::keep::Version { from: at, at, rows })
            };
            before(41, now.rows[..12].to_vec());
            before(20, now.rows[..26].iter().rev().copied().collect());
            before(3, now.rows.iter().rev().copied().collect());
            crate::keep::write(&dir, &kept);
            select(&mut w, &songs, &[1, 3, 4]).await;
            control(&mut w, 'x');
            w.frames(60);
            let cut = titles(&mut w, "m_kitchen");
            assert_eq!(cut.len(), songs.len() - 3, "{tag}");
            written(&mut w, &dir, KITCHEN, |k| k.versions.len() == 5).await;
            open(&mut w);
            for n in 1..=60 {
                w.frames(1);
                if [8, 14, 22, 60].contains(&n) {
                    w.save(&shot(&format!("comes-{n:02}")))
                }
                tokio::time::sleep(Duration::from_millis(2)).await
            }
            let line = |w: &Walk, n: usize| {
                let mut all: Vec<Rect> = w.host.ctx.access_nodes().iter().filter(|a| a.label.contains(", ") && a.label.contains(':') && a.rect.height() > 50.).map(|a| a.rect).collect();
                all.sort_by(|a, b| a.top().total_cmp(&b.top()));
                all.get(n).map(|r| r.center())
            };
            assert!(line(&w, 3).is_some(), "{tag}: four versions before this one");
            let at = line(&w, 0).unwrap();
            w.at(at);
            w.frames(16);
            w.save(&shot("near"));
            w.press(at);
            for n in 1..=50 {
                w.frames(1);
                if [5, 10, 50].contains(&n) {
                    w.save(&shot(&format!("songs-{n:02}")))
                }
            }
            // One step back, and then the way in with the keyboard.
            w.tap(Key::Escape);
            w.frames(40);
            assert!(w.desk().v.sheet.is_some() && w.find("Restore this version").is_none(), "{tag}: back among the versions");
            for _ in 0..12 {
                w.tap(Key::Tab);
                w.frames(2);
                if w.on().contains(':') {
                    break;
                }
            }
            w.save(&shot("keys"));
            w.tap(Key::Enter);
            w.frames(40);
            w.click("Restore this version");
            for n in 1..=60 {
                w.frames(1);
                if [10, 20, 60].contains(&n) {
                    w.save(&shot(&format!("back-{n:02}")))
                }
            }
            assert!(w.desk().v.sheet.is_none(), "{tag}: done");
            assert_eq!(titles(&mut w, "m_kitchen"), songs, "{tag}: as it was");
            assert!(says(&w, "Version restored"), "{tag}");
            w.frames(60);
            control(&mut w, 'z');
            w.frames(60);
            assert_eq!(titles(&mut w, "m_kitchen"), cut, "{tag}: and that can be undone");
            drop(w);
            let _ = std::fs::remove_dir_all(dir);
        }
    }
    css::set_skin(Skin::Glass);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_playlist_is_cleaned_up_as_chosen() {
    for (skin, tag) in skins() {
        for size in [NORMAL, SMALL] {
            let small = size == SMALL;
            let tag = format!("{tag}{}", if small { "-small" } else { "" });
            let shot = |s: &str| format!("108-clean-{tag}-{s}");
            let (mut w, songs) = kitchen(skin, size, false).await;
            let open = |w: &mut Walk| {
                if small {
                    let Demo(desk, ..) = &mut w.app;
                    desk.open_clean(&mut w.host.ctx, "spotify:playlist:m_kitchen", "Kitchen radio")
                } else {
                    tool(w, "Kitchen radio", "Clean up")
                }
            };
            open(&mut w);
            w.frames(60);
            w.save(&shot("none"));
            assert!(w.find("Make a clean copy").is_none(), "{tag}: nothing to do");
            w.click("Close");
            w.frames(40);
            assert!(w.desk().v.sheet.is_none(), "{tag}");

            // Two songs are in it twice, one in another edition, and two do not play.
            let there: HashSet<String> = songs.iter().cloned().collect();
            let other = fixture::all_tracks().into_iter().find(|t| !there.contains(&t.title)).expect("a song that is not in it");
            if let Some(Page::List(l)) = w.desk().pages.get_mut(&list("m_kitchen")).map(Arc::make_mut) {
                let [a, b, c] = [0, 3, 5].map(|i| l.tracks[i].clone());
                let mut add = |t: Track| {
                    l.uids.push(format!("new-{}", l.uids.len()));
                    l.tracks.push(t)
                };
                add(a.clone());
                add(b);
                add(a);
                let (title, album) = (format!("{} - Remastered 2011", c.title), AlbumRef { name: "The Best of It".into(), uri: "spotify:album:best".into() });
                add(Track { uri: "spotify:track:best1".into(), title, album: Some(album), duration_ms: c.duration_ms + 2000, playcount: Some(12_345), ..c });
                add(Track { uri: "spotify:track:gone1".into(), playable: false, ..other.clone() });
                add(Track { uri: "spotify:track:gone2".into(), title: "Never Heard Of".into(), playable: false, ..other.clone() })
            }
            let before = titles(&mut w, "m_kitchen");
            open(&mut w);
            for n in 1..=60 {
                w.frames(1);
                if [8, 16, 60].contains(&n) {
                    w.save(&shot(&format!("comes-{n:02}")))
                }
            }
            w.press(w.find("Clean up").expect("the button"));
            w.frames(30);
            assert_eq!(titles(&mut w, "m_kitchen"), before, "{tag}: nothing goes that was not chosen");
            assert!(w.desk().v.sheet.is_some(), "{tag}");
            let start = Instant::now();
            while w.find("Never Heard Of").is_none() && start.elapsed().as_secs() < 3 {
                // Further down, where the pointer is over the list.
                w.at(vec2(size.0 as f32 * 0.5, size.1 as f32 * 0.5));
                w.events(&[E::Scroll(vec2(0., -200.))]);
                w.frames(20)
            }
            tokio::time::sleep(Duration::from_millis(900)).await;
            w.frames(30);
            w.save(&shot("found"));
            w.click(&other.title);
            w.click("Never Heard Of");
            w.frames(6);
            w.save(&shot("picks"));
            for _ in 0..6 {
                w.events(&[E::Scroll(vec2(0., 300.))]);
                w.frames(20)
            }
            // The first of them with the keyboard.
            for _ in 0..12 {
                w.tap(Key::Tab);
                w.frames(2);
                if w.on() == songs[0] {
                    break;
                }
            }
            assert_eq!(w.on(), songs[0], "{tag}");
            w.tap(Key::Enter);
            w.frames(30);
            let edition = w.host.ctx.access_nodes().iter().rev().find(|n| n.label.contains("The Best of It") && w.host.ctx.screen.contains(n.rect.center())).map(|n| n.rect.center());
            if let Some(at) = edition {
                w.press(at)
            } else {
                assert!(small, "{tag}: the other edition is in sight")
            }
            w.frames(40);
            w.save(&shot("picked"));
            w.press(w.find("Clean up").expect("the button"));
            for n in 1..=60 {
                w.frames(1);
                if [10, 20, 60].contains(&n) {
                    w.save(&shot(&format!("done-{n:02}")))
                }
            }
            assert!(w.desk().v.sheet.is_none(), "{tag}: done");
            let mut want = before.clone();
            want.truncate(songs.len());
            want.push(songs[3].clone());
            want.push(format!("{} - Remastered 2011", songs[5]));
            want.push(other.title.clone());
            if edition.is_some() {
                want.retain(|t| *t != songs[5])
            }
            assert_eq!(titles(&mut w, "m_kitchen"), want, "{tag}: what was not chosen stays");
            assert!(says(&w, "Playlist cleaned up"), "{tag}");
            control(&mut w, 'z');
            w.frames(60);
            assert_eq!(titles(&mut w, "m_kitchen"), before, "{tag}: and back");
        }
    }
    css::set_skin(Skin::Glass);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn playlists_become_files_and_files_playlists() {
    use crate::{care::News as Care, tables::News};
    let dir = std::env::temp_dir().join(format!("rustify-files-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let folders = |dir: &std::path::Path| std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect::<Vec<_>>();
    for (skin, tag) in skins() {
        for size in [NORMAL, SMALL] {
            let tag = format!("{tag}{}", if size == SMALL { "-small" } else { "" });
            let shot = |s: &str| format!("109-files-{tag}-{s}");
            let dir = dir.join(&tag);
            std::fs::create_dir_all(&dir).unwrap();
            let mut w = Walk::new(size).await;
            w.app.0.set_skin(&mut w.host.ctx, skin);
            w.desk().v.edits_are_saved = true;
            w.go(list("m_kitchen")).await;
            let songs = titles(&mut w, "m_kitchen");
            macro_rules! news {
                ($news:expr) => {{
                    let Demo(desk, ..) = &mut w.app;
                    desk.care_news(&mut w.host.ctx, Care::Tables($news))
                }};
            }
            if size == NORMAL {
                w.right_press(w.top("Kitchen radio"));
                w.frames(40);
                w.click("Playlist tools");
                w.frames(40);
                w.save(&shot("tools"));
                assert!(w.node("Save as a file").is_some(), "{tag}");
                w.tap(Key::Escape);
                w.tap(Key::Escape);
                w.frames(40);
                let Demo(desk, ..) = &mut w.app;
                desk.popup(&mut w.host.ctx, Menu::Create);
                w.frames(40);
                w.save(&shot("create"));
                assert!(w.node("Playlist from a file").is_some(), "{tag}");
                w.tap(Key::Escape);
                w.frames(40)
            }
            // The folder and the file are chosen in windows of the system, which a walk does not open.
            w.go(Route::Settings).await;
            w.scroll_to("Save all playlists", 260.).await;
            w.save(&shot("settings"));
            assert!(w.node("Playlist from a file").is_some(), "{tag}");
            news!(News::To(None, dir.to_string_lossy().into_owned()));
            for n in 1..=24 {
                w.frames(1);
                if [6, 24].contains(&n) {
                    w.save(&shot(&format!("begins-{n:02}")))
                }
            }
            let start = Instant::now();
            let mut half = false;
            while !says(&w, "lists saved") {
                w.frames(1);
                tokio::time::sleep(Duration::from_millis(5)).await;
                if !half && start.elapsed().as_millis() > 900 {
                    half = true;
                    w.save(&shot("half"))
                }
                assert!(start.elapsed().as_secs() < 60, "{tag}: it does not end")
            }
            assert!(half, "{tag}: that was too quick to see");
            w.frames(40);
            w.save(&shot("saved"));
            let at = folders(&dir).pop().expect("a folder of its own");
            assert!(at.file_name().unwrap().to_string_lossy().starts_with("Rustify playlists 20"));
            let file = at.join("Kitchen radio.csv");
            let text = std::fs::read_to_string(&file).unwrap();
            assert_eq!(text.lines().count(), songs.len() + 1, "{tag}");
            assert!(at.join("Liked Songs.csv").is_file() && std::fs::read_to_string(at.join("Saved albums.csv")).unwrap().lines().count() > 1);

            // It can be stopped, and what is there stays.
            news!(News::To(None, dir.to_string_lossy().into_owned()));
            w.frames(30);
            w.click("Cancel");
            w.frames(40);
            w.save(&shot("stopped"));
            assert!(says(&w, "Saving stopped. The files that were done stay."), "{tag}");
            tokio::time::sleep(Duration::from_millis(300)).await;
            w.frames(4);
            assert!(w.node("Cancel").is_none(), "{tag}");

            // One of them, from its menu.
            news!(News::To(Some(("spotify:playlist:m_kitchen".into(), "Kitchen radio".into())), dir.to_string_lossy().into_owned()));
            w.wait().await;
            assert_eq!(std::fs::read_to_string(dir.join("Kitchen radio.csv")).unwrap(), text, "{tag}");

            // And back: a name is there already.
            let uris: Vec<String> = text.lines().skip(1).flat_map(crate::clips::links).collect();
            assert_eq!(uris.len(), songs.len(), "{tag}");
            news!(News::Read(Some(("Kitchen radio".into(), uris))));
            w.wait().await;
            w.frames(40);
            w.save(&shot("name"));
            w.press(w.host.ctx.access_nodes().iter().rev().find(|n| n.label == "Create").expect("the button").rect.center());
            w.frames(60);
            w.wait().await;
            w.frames(40);
            w.save(&shot("made"));
            assert_eq!(w.desk().route, Route::item("spotify:playlist:saved"), "{tag}: the new one opens");
            news!(News::Read(None));
            w.frames(30);
            assert!(says(&w, "There are no links to songs in this file"), "{tag}")
        }
    }
    let _ = std::fs::remove_dir_all(dir);
    css::set_skin(Skin::Glass);
}
