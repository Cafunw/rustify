//! Walks: lyrics and the bar of a song.
use super::*;

fn toast(w: &mut Walk) -> String {
    w.host.ctx.toast_texts().last().unwrap_or_default().to_owned()
}
fn playing(w: &mut Walk) -> String {
    w.desk().audio.now_playing.as_ref().expect("a song").uri.clone()
}
/// A key in the settings, the translation below the lines and away again, and one that Spotify brought along.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn lines_have_their_meaning_below() {
    for (skin, tag) in skins() {
        let shot = |name: &str| format!("means-{tag}-{name}");
        let mut w = Walk::new(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.play("water", 1, 20_400, true).await;
        w.desk().v.pane = Pane::Lyrics;
        w.wait().await;
        w.wait().await;
        assert!(w.node("Translation").is_none(), "{tag}: nothing could come of it");

        w.go(Route::Settings).await;
        w.scroll_to("Translation below the lines", 200.).await;
        assert!(w.node("DeepL key").is_none(), "{tag}");
        w.click("Translation below the lines");
        w.wait().await;
        w.save(&shot("0-settings"));
        w.click("DeepL key");
        w.text("nonsense");
        w.tap(Key::Enter);
        w.wait().await;
        assert_eq!(toast(&mut w), "DeepL does not accept this key.", "{tag}");
        assert!(!w.desk().v.translator.key);
        w.click("DeepL key");
        w.text(":fx");
        w.wait().await;
        w.click("Save");
        w.wait().await;
        w.at(vec2(330., 40.));
        w.wait().await;
        assert!(w.desk().v.translator.key, "{tag}");
        w.save(&shot("1-key"));

        // The lyrics next to the settings have it already.
        w.go(Route::home()).await;
        w.desk().v.pane = Pane::Lyrics;
        w.wait().await;
        let chip = w.find("Translation").unwrap_or_else(|| panic!("{tag}: a switch below the lyrics"));
        w.save(&shot("2-panel"));
        let pane = Rect { min: vec2(1000., 60.), max: vec2(1340., 760.) };
        let pane = if skin == Skin::Spotify { rect(400., 60., 500., 660.) } else { pane };
        w.press(chip);
        assert!(!w.desk().extra.translate);
        w.frames(1);
        assert!(w.strip(&shot("3-goes"), pane, 30, 3) >= 4, "{tag}: it goes back with a motion");
        w.wait().await;
        w.save(&shot("4-without"));
        w.press(chip);
        assert!(w.strip(&shot("5-comes"), pane, 30, 3) >= 4, "{tag}: it comes with a motion");
        w.wait().await;

        // Nothing moves, so nothing is drawn.
        w.at(vec2(500., 40.));
        w.frames(90);
        assert!(!w.host.ctx.wants_repaint(), "{tag}: it rests");

        // A song without times, and the next one with the language of the listener.
        w.play("water", 2, 0, true).await;
        w.wait().await;
        w.wait().await;
        w.save(&shot("6-no-times"));
        let uri = playing(&mut w);
        w.desk().pages.insert(Route::Lyrics(uri), Arc::new(Page::Lyrics(lyrics::Lyrics { language: Some("en".into()), ..plain_song() })));
        w.wait().await;
        assert!(w.node("Translation").is_none(), "{tag}: it is in English already");

        // The big player, and a small window.
        w.play("water", 1, 58_000, true).await;
        w.desk().v.stage.mode = 1;
        w.desk().v.expanded = true;
        w.wait().await;
        w.wait().await;
        w.save(&shot("7-big"));
        w.desk().v.expanded = false;
        let mut w = Walk::new(SMALL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.play("water", 1, 20_400, true).await;
        let uri = playing(&mut w);
        w.desk().pages.insert(Route::Lyrics(uri), Arc::new(Page::Lyrics(japanese())));
        w.desk().extra.translate = true;
        w.desk().extra.lyric_latin = true;
        w.desk().v.pane = Pane::Lyrics;
        w.wait().await;
        w.wait().await;
        assert!(w.node("Translation").is_some(), "{tag}: Spotify brought it along, without a key");
        w.save(&shot("8-small"));
    }
    css::set_skin(Skin::Glass);
}
fn plain_song() -> lyrics::Lyrics {
    lyrics::Lyrics { sync_type: "UNSYNCED".into(), lines: vec![lyrics::LyricLine { words: "And start again from two".into(), ..Default::default() }], ..Default::default() }
}
fn japanese() -> lyrics::Lyrics {
    let line = |(n, words): (usize, &str)| lyrics::LyricLine { start_ms: 9_000 + n as u64 * 5_400, words: words.into(), ..Default::default() };
    let lines = ["水までの長い道", "あなたまでの長い道", "歩数を数えて", "二からまた始める"].into_iter().enumerate().map(line).collect();
    let en = ["A long way down to water", "A long way down to you", "I count the steps", "And start again from two"].map(String::from).to_vec();
    let translations = vec![lyrics::Translation { language: "en".into(), lines: en }];
    lyrics::Lyrics { sync_type: "LINE_SYNCED".into(), language: Some("ja".into()), lines, translations, provider_display_name: Some("Rustify fixtures".into()), ..Default::default() }
}

/// What was played a year ago, on Home and among the stats, played again and made a playlist of.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn the_own_past_comes_back() {
    for (skin, tag) in skins() {
        let shot = |name: &str| format!("once-{tag}-{name}");
        let (mut w, _) = kitchen(skin, NORMAL, false).await;
        let tracks = match w.desk().pages.get(&list("m_kitchen")).map(AsRef::as_ref) {
            Some(Page::List(l)) => l.tracks.clone(),
            _ => panic!("no list"),
        };
        let file = std::env::temp_dir().join(format!("once-{tag}-{}.jsonl", std::process::id()));
        let today = stats::day_of(session::now_ms() / 1000);
        let line = |day: i64, t: &Track| {
            let by: Vec<_> = t.artists.iter().map(|a| (a.uri.clone(), a.name.clone())).collect();
            let album = t.album.as_ref().map(|a| (a.uri.clone(), a.name.clone())).unwrap_or_default();
            serde_json::json!({"at": day * 86_400, "day": day, "ms": t.duration_ms, "play": true, "uri": t.uri, "title": t.title, "by": by, "album": album, "art": t.art.pick(200), "len": t.duration_ms}).to_string() + "\n"
        };
        let year = once::back(today, 1);
        let then: String = tracks.iter().take(16).enumerate().flat_map(|(n, t)| (0..=(16 - n) / 5).map(move |k| (year + (n + k) as i64 % 7 - 3, t))).map(|(d, t)| line(d, t)).collect();
        let now: String = tracks.iter().skip(8).take(14).enumerate().flat_map(|(n, t)| (0..=(14 - n) / 3).map(move |k| (today - (n * k) as i64 % 7, t))).map(|(d, t)| line(d, t)).collect();
        std::fs::write(&file, then + &now).expect("a file");
        w.desk().v.meter.file = Some(file.clone());
        w.desk().past_changed();

        w.go(Route::home()).await;
        for _ in 0..5 {
            w.wait().await
        }
        let shelves: Vec<String> = match w.desk().pages.get(&Route::home()).map(AsRef::as_ref) {
            Some(Page::Home(h)) => h.sections.iter().map(|s| s.title.clone()).collect(),
            _ => Vec::new(),
        };
        assert_eq!(shelves[2..4], ["A year ago", "Album birthdays"], "{tag}: {shelves:?}");
        let ages: Vec<String> = match w.desk().pages.get(&Route::home()).map(AsRef::as_ref) {
            Some(Page::Home(h)) => h.sections[3].cards.iter().map(|c| c.subtitle.clone()).collect(),
            _ => Vec::new(),
        };
        assert_eq!(ages[0], "1 year, Today", "{tag}: {ages:?}");
        w.scroll_to(&tracks[0].title, 200.).await;
        w.save(&shot("0-albums"));
        w.scroll_to(&tracks[0].title, 400.).await;
        w.save(&shot("0-home"));

        // Its title leads to all of that time.
        if skin == Skin::Apple {
            w.click("A year ago")
        } else {
            let y = w.node(&tracks[0].title).expect("a card").rect.top() - 20.;
            let all: Vec<Vec2> = w.host.ctx.access_nodes().iter().filter(|n| n.label == "Show all").map(|n| n.rect.center()).collect();
            let own = all.into_iter().min_by(|a, b| (a.y - y).abs().total_cmp(&(b.y - y).abs())).expect("a way to all of it");
            w.press(own)
        }
        w.wait().await;
        w.wait().await;
        assert_eq!((w.desk().route.clone(), w.desk().v.stats.period), (Route::Stats, stats::THEN), "{tag}");
        w.save(&shot("1-then"));
        w.scroll_to("Top songs", 150.).await;
        w.save(&shot("2-songs"));
        let play = w.top("Play");
        w.press(play);
        w.wait().await;
        let a = w.desk().audio.clone();
        let first = tracks[..16].iter().enumerate().max_by_key(|(n, t)| ((16 - n) / 5, t.duration_ms)).map(|(_, t)| t.uri.clone());
        assert_eq!((a.now_playing.as_ref().map(|t| t.uri.clone()), a.context_len), (first, 16), "{tag}: all of them, not only those that are listed");
        w.click("Save as a playlist");
        w.wait().await;
        w.save(&shot("3-save"));
        let name = match &w.desk().v.menu {
            Some(menus::Menu::Edit { name, .. }) => name.clone(),
            _ => panic!("{tag}: no name is asked for"),
        };
        assert!(name.starts_with("Top songs, "), "{tag}: {name}");
        assert_eq!(w.desk().v.create_add_track.as_ref().map(|t| t.len()), Some(16));
        w.tap(Key::Escape);
        w.wait().await;
        w.scroll_up().await;
        w.click("Last 7 days");
        w.wait().await;
        w.save(&shot("4-week"));

        // Who does not want that turns it off, and it is gone at once.
        w.go(Route::Settings).await;
        w.scroll_to("Your own past on Home", 300.).await;
        w.save(&shot("5-settings"));
        w.click("Your own past on Home");
        w.go(Route::home()).await;
        assert!(w.desk().extra.no_past, "{tag}");
        match w.desk().pages.get(&Route::home()).map(AsRef::as_ref) {
            Some(Page::Home(h)) => assert!(h.sections.iter().all(|s| s.title != "A year ago" && s.title != "Album birthdays"), "{tag}"),
            _ => panic!("no Home"),
        }
        _ = std::fs::remove_file(&file);

        let mut w = Walk::new(SMALL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        std::fs::write(&file, tracks.iter().take(16).map(|t| line(year, t)).collect::<String>()).expect("a file");
        w.desk().v.meter.file = Some(file.clone());
        w.desk().v.stats.period = stats::THEN;
        w.go(Route::Stats).await;
        w.save(&shot("6-small"));
        w.scroll_to("Top songs", 150.).await;
        w.save(&shot("7-small-songs"));
        _ = std::fs::remove_file(&file);
    }
    css::set_skin(Skin::Glass);
}
