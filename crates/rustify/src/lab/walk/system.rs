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

/// Has the player do what another program orders, while no frame is drawn.
async fn order(w: &mut Walk, office: &mut orders::Office, name: &str, value: &str) -> orders::Answer {
    let order = match orders::Order::parse(name, value, None) {
        Ok(order) => order,
        Err(e) => return orders::Answer::no(e),
    };
    let line = office.line().clone();
    let mut answer = tokio::spawn(async move { line.ask(order).await });
    loop {
        office.work(&mut w.host.ctx, Some(&mut w.app.0));
        if let Ok(done) = tokio::time::timeout(Duration::from_millis(10), &mut answer).await {
            // The player takes a moment.
            tokio::time::sleep(Duration::from_millis(120)).await;
            return done.expect("an answer");
        }
    }
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn other_programs_control_the_player() {
    let (mut w, _) = kitchen(Skin::Glass, NORMAL, true).await;
    w.desk().v.behind = true;
    let mut office = orders::Office::new();
    let mut heard = office.line().follow();
    macro_rules! order {
        ($name:expr) => { order!($name, "") };
        ($name:expr, $value:expr) => {{
            let said = order(&mut w, &mut office, $name, $value).await;
            assert!(said.ok, "{} {}: {said:?}", $name, $value);
            said
        }};
    }
    macro_rules! now {
        () => { order!("now-playing").data.expect("what is playing") };
    }
    order!("pause");
    let first = now!();
    assert_eq!(first["status"], "paused");
    assert_eq!(first["title"], w.desk().audio.now_playing.as_ref().unwrap().title.as_str());
    assert!(first["url"].as_str().is_some_and(|u| u.starts_with("https://open.spotify.com/track/")), "{first}");
    order!("play");
    assert_eq!(now!()["status"], "playing");
    order!("play");
    assert_eq!(now!()["status"], "playing", "it does not stop what plays");
    order!("play-pause");
    assert_eq!(now!()["status"], "paused");
    order!("volume", "40");
    order!("volume", "+5");
    assert_eq!(now!()["volume"], 45);
    order!("mute");
    assert_eq!(now!()["volume"], 0);
    order!("mute");
    assert_eq!(now!()["volume"], 45);
    order!("seek", "1:00");
    order!("seek", "+10");
    assert!(now!()["position_ms"].as_u64().unwrap().abs_diff(70_000) < 1500);
    order!("shuffle", "on");
    order!("repeat", "one");
    let state = now!();
    assert_eq!((&state["shuffle"], &state["repeat"]), (&true.into(), &"one".into()));
    order!("shuffle", "off");
    order!("repeat", "off");
    let liked = now!()["liked"].as_bool().unwrap();
    for on in [!liked, liked] {
        order!(if on { "like" } else { "unlike" });
        let Walk { app, host, .. } = &mut w;
        app.0.finish_behind(&mut host.ctx, true);
        assert_eq!(now!()["liked"], on);
    }
    assert!(w.desk().v.notes.is_empty(), "whoever asked has an answer already");
    order!("next");
    assert_ne!(now!()["title"], first["title"]);
    // By name, by link, and into the queue.
    let said = order!("play-search", "water");
    assert!(said.message.starts_with("Playing "), "{said:?}");
    assert_eq!(now!()["status"], "playing");
    let said = order!("play", "Kitchen radio");
    now!();
    assert_eq!((said.message.as_str(), w.desk().audio.context_uri.as_str()), ("Playing Kitchen radio", "spotify:playlist:m_kitchen"));
    let song = titles(&mut w, "m_kitchen");
    let uri = match w.desk().pages.get(&list("m_kitchen")).map(AsRef::as_ref) {
        Some(Page::List(l)) => l.tracks[4].uri.clone(),
        _ => panic!("no list"),
    };
    now!();
    let before = coming(&w).len();
    order!("queue", &uri);
    now!();
    assert_eq!((coming(&w)[0].as_str(), coming(&w).len()), (song[4].as_str(), before + 1));
    for (name, value) in [("play", "https://example.com/a"), ("play", "file:///etc/passwd"), ("transfer", "Kitchen")] {
        let said = order(&mut w, &mut office, name, value).await;
        assert!(!said.ok && !said.message.is_empty(), "{name} {value}: {said:?}");
    }
    assert!(order!("devices").data.is_some_and(|d| d.is_array()));
    // Whoever listens hears of the changes, and of nothing else.
    office.work(&mut w.host.ctx, Some(&mut w.app.0));
    heard.borrow_and_update();
    order!("volume", "30");
    office.work(&mut w.host.ctx, Some(&mut w.app.0));
    assert!(heard.has_changed().unwrap() && heard.borrow_and_update().volume == 30);
    for _ in 0..8 {
        tokio::time::sleep(Duration::from_millis(60)).await;
        office.work(&mut w.host.ctx, Some(&mut w.app.0));
    }
    assert!(!heard.has_changed().unwrap(), "{:?}", heard.borrow());
    // Before anybody has signed in there is nobody to ask, but a window to show.
    let line = office.line().clone();
    let (a, b) = (line.clone(), line);
    let (now, show) = (tokio::spawn(async move { a.ask(orders::Order::Now).await }), tokio::spawn(async move { b.ask(orders::Order::Show).await }));
    let mut shown = false;
    while !(now.is_finished() && show.is_finished()) {
        shown |= office.work(&mut w.host.ctx, None);
        tokio::time::sleep(Duration::from_millis(5)).await
    }
    assert!(shown && !now.await.unwrap().ok && show.await.unwrap().ok);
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
        let said: Vec<_> = w.desk().v.notes.drain(..).map(|n| n.1).collect();
        assert!(w.desk().saved(&song.uri) && said == ["Added to Liked Songs"], "{tag}: {said:?}");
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
        for _ in 0..500 {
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

/// Other programs get in once the listener lets them, with the key from the settings.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn other_programs_are_let_in_from_the_settings() {
    use crate::api::{tests::{free_port, send}, Status};
    for (skin, tag) in skins() {
        for (size, name) in [(NORMAL, "normal"), (SMALL, "small")] {
            let mut w = Walk::playing(size).await;
            w.app.0.set_skin(&mut w.host.ctx, skin);
            let mut office = orders::Office::new();
            // Somebody has the first address already.
            let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            w.desk().extra.control_port = taken.local_addr().unwrap().port();
            w.go(Route::Settings).await;
            w.scroll_to("Let other programs control Rustify", 160.).await;
            assert!(w.node("Copy key").is_none() && w.desk().v.api.status() == Status::Off, "{tag}");
            w.click("Let other programs control Rustify");
            macro_rules! until {
                ($status:expr) => {{
                    for _ in 0..400 {
                        office.work(&mut w.host.ctx, Some(&mut w.app.0));
                        if w.desk().v.api.status() == $status {
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(10)).await
                    }
                    assert_eq!(w.desk().v.api.status(), $status, "{tag} {name}");
                    w.wait().await;
                }};
            }
            until!(Status::Taken);
            w.save(&format!("system-control-{tag}-{name}-taken"));
            w.click("Use another address");
            w.frames(2);
            w.desk().extra.control_port = free_port();
            until!(Status::Ready);
            w.scroll_to("Let other programs control Rustify", 160.).await;
            w.save(&format!("system-control-{tag}-{name}"));
            let copied = |w: &mut Walk, label: &str| {
                w.host.ctx.host_commands.clear();
                w.click(label);
                let found = w.host.ctx.host_commands.iter().find_map(|c| match c {
                    HostCommand::Copy(text) => Some(text.clone()),
                    _ => None,
                });
                found.unwrap_or_else(|| panic!("{label} copied nothing"))
            };
            let key = copied(&mut w, "Copy key");
            let (port, _) = w.desk().v.api.door().unwrap();
            assert_eq!(copied(&mut w, "Copy link for OBS"), format!("http://127.0.0.1:{port}/overlay?key={key}"));
            assert!(copied(&mut w, "Copy setup for AI assistants").contains(&format!("http://127.0.0.1:{port}/mcp")));
            assert!(w.host.ctx.access_nodes().iter().all(|n| !n.label.contains(&key)), "{tag}: the key can be read on the screen");
            // A program presses a key.
            let ask = |key: &str| format!("POST /v1/volume HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {key}\r\nContent-Length: 2\r\n\r\n35");
            let text = ask(&key);
            let answer = tokio::spawn(async move { send(port, &text).await });
            while !answer.is_finished() {
                office.work(&mut w.host.ctx, Some(&mut w.app.0));
                tokio::time::sleep(Duration::from_millis(5)).await
            }
            assert_eq!(answer.await.unwrap(), (200, r#"{"ok":true}"#.into()));
            w.wait().await;
            assert!((w.desk().audio.volume - 0.35).abs() < 0.01, "{tag}");
            w.click("New key");
            until!(Status::Ready);
            assert_ne!(copied(&mut w, "Copy key"), key);
            assert_eq!(send(port, &ask(&key)).await.0, 401, "{tag}: the old key still works");
            w.click("Let other programs control Rustify");
            until!(Status::Off);
            assert!(w.node("Copy key").is_none());
            if skin == Skin::Glass && size == NORMAL {
                // The search in the settings finds it by what it is for.
                w.desk().v.settings_query = "stream deck".into();
                w.wait().await;
                w.save("system-control-search");
                assert!(w.node("Let other programs control Rustify").is_some());
            }
        }
    }
}

/// The system says each song once, and only while the listener looks elsewhere.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn the_next_song_is_told_behind_other_windows() {
    let label = "Notify when the song changes";
    for (skin, tag) in skins() {
        let (mut w, _) = kitchen(skin, NORMAL, true).await;
        macro_rules! told {
            () => {{
                w.wait().await;
                w.frames(20);
                std::mem::take(&mut w.desk().v.notes)
            }};
        }
        macro_rules! next {
            () => {{
                let before = w.desk().audio.now_playing.as_ref().unwrap().uri.clone();
                w.desk().skip(1);
                for _ in 0..200 {
                    w.frames(1);
                    if w.desk().audio.now_playing.as_ref().is_some_and(|t| t.uri != before) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await
                }
                w.desk().audio.now_playing.clone().unwrap()
            }};
        }
        w.desk().v.behind = true;
        next!();
        assert!(told!().is_empty(), "{tag}: nobody asked for notes");
        w.desk().v.behind = false;
        w.go(Route::Settings).await;
        w.scroll_to(label, 220.).await;
        w.click(label);
        w.wait().await;
        w.save(&format!("system-notes-{tag}"));
        assert!(w.desk().extra.song_notes);
        next!();
        assert!(told!().is_empty(), "{tag}: the window says it");
        w.desk().v.behind = true;
        assert!(told!().is_empty(), "{tag}: this song is known");
        let song = next!();
        assert_eq!(told!(), [(song.title.clone(), song.artist_names.clone())], "{tag}");
        w.desk().toggle();
        w.wait().await;
        w.desk().toggle();
        assert!(told!().is_empty(), "{tag}: it only went on");
        w.desk().v.mini_there = true;
        next!();
        assert!(told!().is_empty(), "{tag}: the small player says it");
        w.desk().v.mini_there = false;
        next!();
        assert_eq!(told!().len(), 1, "{tag}");
        w.desk().v.behind = false;
        w.click(label);
        assert!(!w.desk().extra.song_notes);
    }
}

/// Everything goes into a file and comes back from it on another computer, as far as the listener wants that.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn settings_move_to_another_computer() {
    let dir = std::env::temp_dir().join(format!("rustify-move-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let css = css::default_css_path();
    let theirs = std::fs::read(&css).ok();
    let line = |uri: &str| format!("{{\"at\":1700000000,\"day\":19675,\"ms\":60000,\"play\":true,\"uri\":\"{uri}\",\"title\":\"A\"}}\n");
    // Here is what the other computer has.
    let mut w = Walk::playing(NORMAL).await;
    w.desk().extra.offset = 700;
    w.desk().extra.eq_gains[0] = 6.;
    w.desk().extra.zoom = 1;
    w.desk().extra.may_sleep = true;
    w.desk().extra.connect_id = "of-the-other-computer".into();
    user_data::write_settings(&css, b":root { --accent: #ff8800; }").unwrap();
    let there = dir.join("there.jsonl");
    std::fs::write(&there, line("spotify:track:a") + &line("spotify:track:b") + &line("file:///secret.mp3")).unwrap();
    w.desk().v.meter.file = Some(there);
    w.desk().save_backup(dir.to_string_lossy().into_owned());
    w.wait().await;
    w.save("system-move-saved");
    let file = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "json")).expect("a file");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("#ff8800") && text.contains("spotify:track:b") && !text.contains("secret") && !text.contains("of-the-other-computer"));

    for (skin, tag) in skins() {
        for (size, name) in [(NORMAL, "normal"), (SMALL, "small")] {
            let mut w = Walk::playing(size).await;
            w.app.0.set_skin(&mut w.host.ctx, skin);
            let here = dir.join(format!("{tag}-{name}.jsonl"));
            std::fs::write(&here, line("spotify:track:a") + &line("spotify:track:mine")).unwrap();
            w.desk().v.meter.file = Some(here.clone());
            user_data::write_settings(&css, b"/* mine */").unwrap();
            w.go(Route::Settings).await;
            w.scroll_to("Load from a file", 260.).await;
            w.save(&format!("system-move-{tag}-{name}"));
            assert!(w.node("Undo").is_none());
            let found = backup::Found::read(&file).unwrap_or_else(|e| panic!("{e}"));
            let Walk { app, host, .. } = &mut w;
            app.0.backup_news(&mut host.ctx, backup::News::Found(Ok(found)));
            w.wait().await;
            w.save(&format!("system-move-{tag}-{name}-choose"));
            let [last, load] = ["Listening stats", "Load"].map(|l| w.host.ctx.access_nodes().iter().rev().find(|n| n.label == l).unwrap().rect);
            assert!(last.bottom() < load.top(), "{tag} {name}: the buttons cover the last part");
            w.click("Appearance and themes");
            w.click("Load");
            w.wait().await;
            let d = w.desk();
            assert_eq!((d.extra.offset, d.extra.eq_gains[0], d.extra.zoom, d.extra.skin), (700, 6., 0, Some(skin)), "{tag} {name}");
            assert!(d.extra.may_sleep, "{tag} {name}");
            // The player has heard of it too: the computer may fall asleep while this plays.
            d.player.send(PlayerCommand::SetPaused(false));
            for _ in 0..20 {
                w.frames(1);
                tokio::time::sleep(Duration::from_millis(20)).await
            }
            assert!(w.desk().local.is_playing() && !awake::HELD.load(std::sync::atomic::Ordering::Relaxed), "{tag} {name}");
            let d = w.desk();
            assert!(d.extra.connect_id != "of-the-other-computer");
            assert_eq!(std::fs::read(&css).unwrap(), b"/* mine */", "{tag}: nobody asked for the look");
            assert_eq!(std::fs::read_to_string(&here).unwrap().lines().count(), 3, "{tag}: a song was counted twice");
            w.save(&format!("system-move-{tag}-{name}-loaded"));
            w.click("Undo");
            w.wait().await;
            for _ in 0..200 {
                if awake::HELD.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                w.frames(1);
                tokio::time::sleep(Duration::from_millis(20)).await
            }
            assert!(awake::HELD.load(std::sync::atomic::Ordering::Relaxed), "{tag} {name}: as it was before");
            w.desk().player.send(PlayerCommand::SetPaused(true));
            w.wait().await;
            let d = w.desk();
            assert_eq!((d.extra.offset, d.extra.eq_gains[0]), (0, 0.), "{tag} {name}");
            let left = std::fs::read_to_string(&here).unwrap();
            assert!(left.lines().count() == 2 && left.contains("mine"), "{tag}: {left}");
            // The look of the other computer, and the way back.
            let found = backup::Found::read(&file).unwrap_or_else(|e| panic!("{e}"));
            w.desk().load_backup(found);
            w.wait().await;
            assert!(w.desk().extra.zoom == 1 && std::fs::read(&css).unwrap().starts_with(b":root"), "{tag}");
            w.save(&format!("system-move-{tag}-{name}-look"));
            w.desk().take_back();
            w.wait().await;
            assert!(w.desk().extra.zoom == 0 && w.desk().extra.skin == Some(skin) && std::fs::read(&css).unwrap() == b"/* mine */", "{tag}");
        }
    }
    let Walk { app, host, .. } = &mut w;
    app.0.backup_news(&mut host.ctx, backup::News::Found(backup::Found::read(&dir.join("there.jsonl"))));
    w.wait().await;
    w.save("system-move-wrong");
    match theirs {
        Some(old) => user_data::write_settings(&css, &old).unwrap(),
        None => std::fs::remove_file(&css).unwrap(),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Each setting stands under the heading that it belongs to.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn settings_stand_under_their_headings() {
    for (skin, tag) in skins() {
        // High enough for all of them at once.
        let mut w = Walk::new((1000, 7600)).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.go(Route::Settings).await;
        w.save(&format!("settings-{tag}-all"));
        let named = |w: &Walk| -> Vec<(String, f32)> { w.host.ctx.access_nodes().iter().map(|n| (n.label.clone(), n.rect.top())).collect() };
        let all = named(&w);
        let at = |label: &str| all.iter().find(|n| n.0 == label).unwrap_or_else(|| panic!("{tag}: no {label}")).1;
        let loads = at("Change…");
        for label in ["Shuffle", "Auto-advance", "Remember my place in lists", "Media keys", "Spotify Connect (beta)"] {
            assert!(at(label) < loads, "{tag}: {label} is no download")
        }
        for label in ["Waveform as the progress bar", "Your memories on Home", "Recommended songs below my playlists", "Canvas in Now Playing"] {
            assert!(!all.iter().any(|n| n.0 == label), "{tag}: {label} is how it looks")
        }
        // Those have a page of their own beside the themes.
        w.adjust().await;
        w.save(&format!("settings-{tag}-looks"));
        let looks = named(&w);
        for label in ["Waveform as the progress bar", "Your memories on Home", "Recommended songs below my playlists", "Canvas in Now Playing", "Traces on the progress bar", "Lively", "Reduce motion"] {
            assert_eq!(looks.iter().filter(|n| n.0 == label).count(), 1, "{tag}: {label}")
        }
    }
    css::set_skin(Skin::Glass);
}
