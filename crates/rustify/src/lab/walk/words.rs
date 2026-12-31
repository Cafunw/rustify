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
        w.desk().extra.translate = true;
        w.desk().extra.lyric_latin = true;
        w.desk().v.pane = Pane::Lyrics;
        w.wait().await;
        let uri = Route::Lyrics(playing(&mut w));
        // Its own lyrics come first, and would take the place of these.
        for _ in 0..200 {
            if w.desk().pages.contains_key(&uri) && !w.desk().loading.contains_key(&uri) {
                break;
            }
            w.frames(1);
            tokio::time::sleep(Duration::from_millis(20)).await
        }
        w.desk().pages.insert(uri, Arc::new(Page::Lyrics(japanese())));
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
        w.adjust().await;
        w.scroll_to("Your memories on Home", 300.).await;
        w.save(&shot("5-settings"));
        w.click("Your memories on Home");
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

/// Alt over a list lets the songs be heard, while the one that plays waits at its place.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn songs_are_heard_under_the_pointer() {
    const ALT: Modifiers = Modifiers { alt: true, shift: false, ctrl: false, command: false, system: false };
    /// Until the player says so, or for a second.
    async fn until(w: &mut Walk, done: impl Fn(&PlayerState) -> bool) -> bool {
        for _ in 0..80 {
            w.frames(1);
            tokio::time::sleep(Duration::from_millis(12)).await;
            if done(&w.desk().local) {
                return true;
            }
        }
        false
    }
    for (skin, tag) in skins() {
        let shot = |name: &str| format!("taste-{tag}-{name}");
        let (mut w, songs) = kitchen(skin, NORMAL, false).await;
        w.desk().player.set_volume(0.5);
        w.play("water", 1, 20_000, false).await;
        w.go(list("m_kitchen")).await;
        let row = |w: &Walk, name: &str| w.node(name).unwrap_or_else(|| panic!("no row {name}")).rect;
        let list_of: Vec<Track> = match w.desk().pages.get(&list("m_kitchen")).map(AsRef::as_ref) {
            Some(Page::List(l)) => l.tracks.clone(),
            _ => panic!("no list"),
        };
        let nth = |has: bool, n: usize| list_of.iter().take(7).filter(|t| t.uri.contains("ferry") != has).nth(n).map(|t| t.title.clone()).expect("such a song");
        let (first, second, none) = (nth(true, 0), nth(true, 1), nth(false, 0));
        assert!(songs.contains(&first));
        let a = row(&w, &first);
        let at = |a: Rect, x: f32| vec2(a.left() + a.width() * x, a.center().y);

        // Alt alone does nothing, as it begins many shortcuts. Neither does the pointer alone.
        w.at(at(a, 0.4));
        w.events(&[E::Modifiers(ALT)]);
        assert!(!until(&mut w, |s| s.taste.is_some()).await, "{tag}: nothing was asked for yet");
        // Quickly over some rows, which are not asked for.
        for n in 0..6 {
            w.at(at(a, 0.4) + vec2(0., 50. * n as f32));
            w.frames(2)
        }
        assert!(w.desk().v.taste.asked() == 0, "{tag}");
        w.at(at(a, 0.45));
        assert!(until(&mut w, |s| s.taste.is_some()).await, "{tag}: the song is heard");
        let (place, all) = w.desk().local.taste.expect("a place");
        assert!(all == 30_000 && (10_000..14_000).contains(&place), "{tag}: {place} of {all}");
        assert!(w.desk().v.taste.asked() <= 2, "{tag}: only where the pointer rested");
        let waits = w.desk().local.clone();
        assert!(waits.is_playing() && waits.now_playing.as_ref().is_some_and(|t| t.title != first));
        w.frames(30);
        w.save(&shot("0-row"));
        w.at(at(a, 0.9));
        assert!(until(&mut w, |s| s.taste.is_some_and(|t| t.0 > 22_000)).await, "{tag}: near its end");
        w.frames(20);
        w.save(&shot("1-end"));
        let strip = Rect { min: vec2(a.left(), a.top() - 60.), max: vec2(a.left() + a.width() * 0.5, a.bottom() + 60.) };
        // In Music the covers of two rows change places, and in the others the sign follows the pointer.
        w.at(if skin == Skin::Apple { at(row(&w, &second), 0.1) } else { at(a, 0.1) });
        assert!(w.strip(&shot("2-moves"), strip, 48, 2) > 8, "{tag}: it moves with the pointer and the sound");

        // Over to another one, and to one that has no preview.
        let b = row(&w, &second);
        w.at(at(b, 0.2));
        w.frames(4);
        assert!(until(&mut w, |s| s.taste.is_some_and(|t| t.0 < 9_000)).await, "{tag}: the other song");
        let c = row(&w, &none);
        w.at(at(c, 0.3));
        assert!(until(&mut w, |s| s.taste.is_none()).await, "{tag}: silence");
        until(&mut w, |_| false).await;
        w.save(&shot("3-none"));
        let still = w.desk().local.position_ms;
        assert!(still <= waits.position_ms + 250, "{tag}: it waits at {} and is at {still}", waits.position_ms);
        // A shortcut with Alt is not in its way.
        w.at(at(b, 0.2));
        assert!(until(&mut w, |s| s.taste.is_some()).await);
        w.events(&[E::Key(Key::Char('j'))]);
        assert!(until(&mut w, |s| s.taste.is_none() && s.position_ms > still + 100).await, "{tag}: the song goes on");
        w.events(&[E::Modifiers(Modifiers::default())]);
        w.frames(3);

        // Let go, and what played goes on where it was.
        w.events(&[E::Modifiers(ALT)]);
        w.at(at(b, 0.5));
        assert!(until(&mut w, |s| s.taste.is_some()).await);
        let still = w.desk().local.position_ms;
        w.events(&[E::Modifiers(Modifiers::default())]);
        assert!(until(&mut w, |s| s.taste.is_none() && s.position_ms > still + 100).await, "{tag}: it goes on");
        assert!(w.desk().local.position_ms < still + 1_500);
        w.wait().await;
        assert!(!w.host.ctx.input.modifiers.alt && w.desk().v.taste.rests(), "{tag}: nothing is left of it");

        // The queue is a list too.
        w.desk().v.pane = Pane::Queue;
        w.wait().await;
        let q = w.desk().v.queue_rows.first().expect("a line of the queue").1;
        w.events(&[E::Modifiers(ALT)]);
        w.at(q.center());
        w.at(q.center() + vec2(9., 0.));
        assert!(until(&mut w, |s| s.taste.is_some()).await, "{tag}: from the queue");
        w.frames(20);
        w.save(&shot("4-queue"));
        w.events(&[E::Modifiers(Modifiers::default())]);
        w.wait().await;

        // Who does not want it turns it off.
        w.go(Route::Settings).await;
        w.scroll_to("Preview under the pointer", 300.).await;
        w.save(&shot("5-settings"));
        w.click("Preview under the pointer");
        assert!(w.desk().extra.no_taste);
        w.go(list("m_kitchen")).await;
        let a = row(&w, &first);
        w.at(at(a, 0.4));
        w.events(&[E::Modifiers(ALT)]);
        w.at(at(a, 0.6));
        assert!(!until(&mut w, |s| s.taste.is_some()).await, "{tag}: it is off");
    }
    css::set_skin(Skin::Glass);
}

/// The line of the time is heard while it is dragged, from a file that is on the disk.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn the_line_of_the_time_is_heard() {
    for (skin, tag) in skins() {
        let mut w = Walk::new(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        play_sound(&mut w, "water").await;
        w.wait().await;
        assert!(w.desk().local.is_playing(), "{tag}");
        let a = w.node("Seek").expect("a line to drag").rect;
        let at = |x: f32| vec2(a.left() + a.width() * x, a.center().y);
        w.at(at(0.2));
        w.events(&[E::PointerDown]);
        let before = w.desk().local.position_ms;
        let mut heard = Vec::new();
        for n in 0..24 {
            w.at(at(0.2 + 0.02 * n as f32));
            for _ in 0..6 {
                w.frames(1);
                tokio::time::sleep(Duration::from_millis(16)).await
            }
            heard.extend(w.desk().local.taste.map(|t| t.0))
        }
        assert!(heard.len() > 12 && heard.windows(2).all(|p| p[0] <= p[1] + 200) && heard[heard.len() - 1] > heard[0] + 60_000, "{tag}: {heard:?}");
        assert!(w.desk().local.position_ms <= before + 700, "{tag}: what plays waits");
        w.save(&format!("taste-{tag}-6-line"));
        w.events(&[E::PointerUp]);
        w.wait().await;
        let s = w.desk().local.clone();
        assert!(s.taste.is_none() && s.is_playing(), "{tag}");
        assert!((s.position_ms as f32 / s.duration_ms as f32 - 0.66).abs() < 0.05, "{tag}: {} of {}", s.position_ms, s.duration_ms);
    }
    css::set_skin(Skin::Glass);
}

/// The progress bar can be the waveform of the song, where it has one.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn the_bar_is_the_wave_of_the_song() {
    async fn rest(w: &mut Walk) {
        for _ in 0..40 {
            w.frames(3);
            tokio::time::sleep(Duration::from_millis(10)).await
        }
    }
    for (skin, tag) in skins() {
        let shot = |name: &str| format!("wave-{tag}-{name}");
        let mut w = Walk::new(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.play("water", 1, 80_000, false).await;
        rest(&mut w).await;
        assert!(!w.desk().extra.wave_bar && w.desk().v.wave.shown() == 0., "{tag}: the line is what everyone knows");
        w.save(&shot("0-line"));

        // It is a choice in the settings, which shows at once.
        w.adjust().await;
        w.scroll_to("Waveform as the progress bar", 300.).await;
        w.click("Waveform as the progress bar");
        assert!(w.desk().extra.wave_bar);
        let bar = w.node("Seek").expect("the bar").rect;
        let around = Rect { min: bar.min - vec2(50., 30.), max: bar.max + vec2(50., 24.) };
        for _ in 0..100 {
            w.frames(1);
            if w.desk().v.wave.shown() > 0. {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await
        }
        assert!(w.strip(&shot("1-comes"), around, 48, 3) > 6, "{tag}: it grows out of the line");
        rest(&mut w).await;
        assert_eq!(w.desk().v.wave.shown(), 1., "{tag}");
        w.save(&shot("2-wave"));

        // The pointer finds a place in it, and a drag goes there.
        let at = |x: f32| vec2(bar.left() + bar.width() * x, bar.center().y);
        w.at(at(0.62));
        w.frames(30);
        w.save(&shot("3-near"));
        let before = w.desk().audio.position_ms;
        w.at(at(0.3));
        w.events(&[E::PointerDown]);
        for n in 0..20 {
            w.at(at(0.3 + 0.02 * n as f32));
            w.frames(2)
        }
        w.save(&shot("4-held"));
        w.events(&[E::PointerUp]);
        rest(&mut w).await;
        let s = w.desk().audio.clone();
        assert!((s.position_ms as f32 / s.duration_ms as f32 - 0.68).abs() < 0.04 && s.position_ms > before, "{tag}: {} of {}", s.position_ms, s.duration_ms);
        w.at(vec2(NORMAL.0 as f32 * 0.5, 300.));

        // The keyboard moves it too, and it is told as a slider.
        assert!(w.node("Seek").is_some_and(|n| n.role == Role::Slider));

        // One wave turns into the next.
        let song = |w: &mut Walk| w.desk().audio.now_playing.as_ref().map(|t| t.uri.clone());
        let last = song(&mut w);
        w.desk().skip(1);
        for _ in 0..1_000 {
            w.frames(1);
            if song(&mut w) != last {
                break;
            }
            tokio::time::sleep(Duration::from_millis(3)).await
        }
        assert!(w.strip(&shot("5-next"), around, 60, 2) > 6, "{tag}");
        rest(&mut w).await;
        assert_eq!(w.desk().v.wave.shown(), 1., "{tag}: the next one has a wave too");
        // Paused it lies down and is still.
        w.desk().toggle();
        rest(&mut w).await;
        w.save(&shot("6-paused"));
        w.frames(5);
        assert!(!w.host.ctx.wants_repaint(), "{tag}: nothing moves");

        // A song without one has the plain line.
        w.play("ferry", 0, 40_000, false).await;
        rest(&mut w).await;
        assert_eq!(w.desk().v.wave.shown(), 0., "{tag}: no wave, so a line");
        w.save(&shot("7-none"));

        // The big player and a small window.
        w.play("water", 1, 80_000, false).await;
        w.desk().v.expanded = true;
        rest(&mut w).await;
        w.save(&shot("8-big"));
        w.desk().v.expanded = false;

        // A file of this computer is read once, and has its own.
        play_sound(&mut w, "water").await;
        rest(&mut w).await;
        rest(&mut w).await;
        let s = w.desk().v.wave.shown();
        assert!(w.desk().audio.now_playing.as_ref().is_some_and(|t| t.uri == "spotify:local:sound") && s == 1., "{tag}: {s}");
        w.save(&shot("a-file"));
        let mut w = Walk::new(SMALL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.desk().extra.wave_bar = true;
        w.play("water", 1, 80_000, false).await;
        rest(&mut w).await;
        w.save(&shot("9-small"));
    }
    css::set_skin(Skin::Glass);
}
