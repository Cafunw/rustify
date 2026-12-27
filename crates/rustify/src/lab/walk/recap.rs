//! Walks: the past and the story of a song.
use super::*;
use crate::{diary, history};

/// A file as Spotify sends it, with three years of plays of these songs before `today`.
fn spotify_file(at: &std::path::Path, tracks: &[Track], today: i64) -> usize {
    let mut all = Vec::new();
    for back in (20..1100i64).step_by(2) {
        // Some weeks have no music, and the evenings have more than the mornings.
        if back / 7 % 9 == 4 {
            continue;
        }
        for n in 0..1 + (back * 7 + 3) % 6 {
            let t = &tracks[((back / 60 * 3 + n * n * (n + back) % 13) as usize) % tracks.len()];
            let second = (today - back) * 86_400 + 17 * 3600 + n * 1500 - (back % 5) * 7000;
            let end = second + t.duration_ms as i64 / 1000;
            all.push(serde_json::json!({
                "ts": format!("{}Z", &session::iso(end as u64 * 1000)[..19]),
                "ms_played": t.duration_ms,
                "master_metadata_track_name": t.title,
                "master_metadata_album_artist_name": t.artists.first().map(|a| &a.name),
                "master_metadata_album_album_name": t.album.as_ref().map(|a| &a.name),
                "spotify_track_uri": t.uri,
                "reason_end": "trackdone",
            }))
        }
    }
    std::fs::write(at, serde_json::to_string(&all).unwrap()).unwrap();
    all.len()
}
/// Waits until everything that is read in the background is there.
pub(super) async fn rests(w: &mut Walk) {
    for _ in 0..3 {
        w.wait().await
    }
}
/// The place of the title of a card.
fn title(w: &Walk, label: &str) -> Vec2 {
    w.host.ctx.access_nodes().iter().rev().find(|n| n.label == label).unwrap_or_else(|| panic!("no title {label}")).rect.min
}
fn there(w: &Walk, label: &str) -> bool {
    w.host.ctx.access_nodes().iter().any(|n| n.label == label)
}

/// A new folder with the history of three years in it, and where the plays of this computer would be.
pub(super) async fn years(w: &mut Walk, dir: &std::path::Path) -> std::path::PathBuf {
    let tracks: Vec<Track> = match w.desk().pages.get(&list("m_kitchen")).map(AsRef::as_ref) {
        Some(Page::List(l)) => l.tracks.clone(),
        _ => panic!("no list"),
    };
    _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).unwrap();
    let (file, export) = (dir.join("listening.jsonl"), dir.join("Streaming_History_Audio_2023-2026_0.json"));
    spotify_file(&export, &tracks, stats::day_of(session::now_ms() / 1000));
    w.desk().v.meter.file = Some(file.clone());
    w.go(Route::Stats).await;
    w.desk().add_history(vec![export.to_string_lossy().into_owned()]);
    rests(w).await;
    file
}
/// The names of the pictures of a recap that are there to be pressed.
fn lines(w: &Walk) -> Vec<String> {
    let top = |n: &&rust_glass::accessibility::Node| n.rect.height() == 32. && n.rect.top() < 50. && !["Pause", "Continue", "Close"].contains(&n.label.as_str());
    w.host.ctx.access_nodes().iter().filter(top).map(|n| n.label.clone()).collect()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_year_is_told_in_pictures() {
    let dir = std::env::temp_dir().join(format!("rustify-year-{}", std::process::id()));
    for (skin, tag) in skins() {
        let shot = |s: &str| format!("recap-{tag}-{s}");
        let (mut w, _) = kitchen(skin, NORMAL, false).await;
        let file = years(&mut w, &dir).await;
        w.click("Recap");
        w.frames(4);
        w.save(&shot("0-comes"));
        rests(&mut w).await;
        w.save(&shot("1-year"));
        w.scroll_to("Top songs", 130.).await;
        w.save(&shot("2-lists"));
        w.scroll_up().await;

        // A year without goals offers to set some. The first one is where the year leads.
        w.click("Set goals");
        rests(&mut w).await;
        w.save(&shot("3-goals"));
        for name in ["Hours", "Songs", "Artists", "Albums"] {
            w.click(&format!("Higher goal: {name}"));
            w.frames(20)
        }
        while w.desk().extra.goals[3] > 0 {
            w.click("Lower goal: Albums");
            w.frames(4)
        }
        w.click("Higher goal: Hours");
        w.frames(40);
        w.save(&shot("3-set"));
        let goals = w.desk().extra.goals;
        assert!(goals[0] > 0 && goals[1] > 0 && goals[2] > 0 && goals[3] == 0, "{tag}: {goals:?}");
        w.tap(Key::Escape);
        rests(&mut w).await;
        w.save(&shot("4-goals"));
        assert!(there(&w, "Change goals") && w.find("Set goals").is_none(), "{tag}");

        // Another year, and a month of it.
        w.click("Year before");
        rests(&mut w).await;
        w.save(&shot("5-before"));
        assert!(w.find("Change goals").is_none(), "{tag}: goals are for the year that runs");
        w.click("Mar");
        rests(&mut w).await;
        w.save(&shot("6-month"));
        w.desk().v.meter.file = None;

        // In a small window everything has its place too.
        let mut w = Walk::new(SMALL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.desk().v.meter.file = Some(file.clone());
        w.desk().extra.goals = goals;
        w.go(Route::Stats).await;
        rests(&mut w).await;
        w.click("Recap");
        rests(&mut w).await;
        w.save(&shot("small-0"));
        w.scroll_to("Watch recap", 130.).await;
        w.save(&shot("small-1"));
        w.click("Watch recap");
        for _ in 0..3 {
            w.tap(Key::Right);
            w.frames(20)
        }
        w.wait().await;
        w.frames(100);
        w.save(&shot("small-2"));
        w.desk().v.meter.file = None
    }
    _ = std::fs::remove_dir_all(&dir);
    css::set_skin(Skin::Glass);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn the_pictures_of_a_year_go_by() {
    let dir = std::env::temp_dir().join(format!("rustify-reel-{}", std::process::id()));
    for (skin, tag) in skins() {
        let shot = |s: &str| format!("recap-{tag}-{s}");
        let (mut w, _) = kitchen(skin, NORMAL, false).await;
        years(&mut w, &dir).await;
        w.click("Recap");
        rests(&mut w).await;
        w.click("Year before");
        rests(&mut w).await;
        w.click("Mar");
        rests(&mut w).await;
        w.click("Watch recap");
        w.frames(110);
        w.save(&shot("6-opens"));
        w.tap(Key::Escape);
        w.frames(40);
        // Whoever was heard for the first time in a year has a picture of their own.
        w.click("Year before");
        rests(&mut w).await;
        w.click("Watch recap");
        w.frames(10);
        w.click("New to you");
        w.wait().await;
        w.frames(100);
        w.save(&shot("6-found"));
        w.tap(Key::Escape);
        w.frames(40);
        w.click("Year after");
        rests(&mut w).await;
        w.click("Year after");
        rests(&mut w).await;

        // The pictures go by on their own, and wait when they are told to.
        w.click("Watch recap");
        w.frames(8);
        w.save(&shot("a-opens"));
        rests(&mut w).await;
        w.tap(Key::Space);
        w.frames(90);
        w.save(&shot("a-0"));
        let all = lines(&w);
        assert!(all.len() >= 8, "{tag}: {all:?}");
        for n in 1..all.len() {
            w.tap(Key::Right);
            if n == 2 {
                w.frames(9);
                w.save(&shot("a-turns"))
            }
            w.wait().await;
            w.frames(90);
            w.save(&shot(&format!("a-{n}")))
        }
        w.save(&shot("a-last"));
        assert!(w.find("Next").is_none() || !w.host.ctx.wants_repaint(), "{tag}: the last one stays");
        // One of them as a file.
        w.desk().save_shown(dir.clone());
        for _ in 0..100 {
            w.frames(1);
            tokio::time::sleep(Duration::from_millis(50)).await;
            if w.desk().v.diary.saved.is_some() {
                break;
            }
        }
        w.frames(30);
        w.save(&shot("b-saved"));
        let card = w.desk().v.diary.saved.clone().expect("a picture");
        let img = image::open(&card).expect("a PNG");
        assert_eq!((img.width(), img.height()), (1080, 1350), "{tag}");
        std::fs::copy(&card, w.out.join(shot("b-card") + ".png")).unwrap();
        w.tap(Key::Left);
        w.frames(5);
        w.tap(Key::Escape);
        w.frames(40);
        assert!(w.desk().v.reel.is_none(), "{tag}");
        // Alone they go on.
        w.click("Watch recap");
        w.frames(60 * 7);
        assert_eq!(w.desk().v.reel.as_ref().map(|r| r.at), Some(1), "{tag}");
        assert!(w.desk().v.reel.is_some(), "{tag}");
        w.save(&shot("c-alone"));
        w.desk().v.meter.file = None
    }
    _ = std::fs::remove_dir_all(&dir);
    css::set_skin(Skin::Glass);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn the_years_before_come_from_a_file() {
    let dir = std::env::temp_dir().join(format!("rustify-past-{}", std::process::id()));
    for (skin, tag) in skins() {
        let shot = |s: &str| format!("past-{tag}-{s}");
        let (mut w, _) = kitchen(skin, NORMAL, false).await;
        let tracks: Vec<Track> = match w.desk().pages.get(&list("m_kitchen")).map(AsRef::as_ref) {
            Some(Page::List(l)) => l.tracks.clone(),
            _ => panic!("no list"),
        };
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (file, export) = (dir.join("listening.jsonl"), dir.join("Streaming_History_Audio_2023-2026_0.json"));
        let today = stats::day_of(session::now_ms() / 1000);
        let plays = spotify_file(&export, &tracks, today);
        w.desk().v.meter.file = Some(file.clone());

        // The page has nothing yet, and says where more could come from.
        w.go(Route::Stats).await;
        w.save(&shot("0-empty"));
        w.click(diary::ADD);
        w.frames(5);
        w.save(&shot("1-comes"));
        w.wait().await;
        w.save(&shot("1-sheet"));
        assert!(there(&w, "Choose the files") && w.find("Remove").is_none(), "{tag}");
        w.desk().add_history(vec![export.to_string_lossy().into_owned()]);
        rests(&mut w).await;
        w.save(&shot("2-added"));
        assert!(there(&w, "Remove"), "{tag}: a way back");
        let past = std::fs::read_to_string(history::beside(&file)).expect("a file of its own");
        assert!(!file.exists() && past.lines().count() > plays, "{tag}: what was counted here stays for itself");
        assert!(past.contains("\"asked\":true") && past.contains("\"art\":"), "{tag}: Spotify was asked for the covers");
        // What is there already does not come twice.
        w.desk().add_history(vec![export.to_string_lossy().into_owned()]);
        rests(&mut w).await;
        assert_eq!(std::fs::read_to_string(history::beside(&file)).unwrap(), past, "{tag}");
        w.tap(Key::Escape);
        rests(&mut w).await;
        assert!(w.desk().v.sheet.is_none(), "{tag}");

        w.scroll_up().await;
        w.click("All time");
        rests(&mut w).await;
        w.save(&shot("3-all"));
        w.scroll_to("Top songs", 130.).await;
        w.save(&shot("4-lists"));
        w.scroll_to("By hour", 130.).await;
        w.save(&shot("5-hours"));
        // The bars and the days say what they stand for.
        let hours = title(&w, "By hour");
        w.at(hours + vec2(330., 100.));
        w.frames(30);
        w.save(&shot("5-hour"));
        let day = title(&w, "Day by day");
        w.at(day + vec2(300., 110.));
        w.frames(30);
        w.save(&shot("6-day"));
        w.at(Vec2::ZERO);
        w.scroll_to("How your top songs sound", 300.).await;
        w.save(&shot("7-sound"));

        // A song tells what the listener had with it.
        w.go(Route::item(&tracks[0].uri)).await;
        rests(&mut w).await;
        w.scroll_to("You and this song", 300.).await;
        w.save(&shot("8-song"));

        // All of it goes again, and comes back.
        w.go(Route::Stats).await;
        rests(&mut w).await;
        w.scroll_to("Listening history", 500.).await;
        w.save(&shot("9-foot"));
        w.click("Listening history");
        rests(&mut w).await;
        w.click("Remove");
        for _ in 0..40 {
            w.frames(1);
            tokio::time::sleep(Duration::from_millis(10)).await
        }
        w.save(&shot("9-removed"));
        assert!(!history::beside(&file).exists(), "{tag}");
        w.click("Undo: Spotify history removed");
        rests(&mut w).await;
        assert_eq!(std::fs::read_to_string(history::beside(&file)).unwrap(), past, "{tag}: as it was");
        w.tap(Key::Escape);
        rests(&mut w).await;

        // In a small window everything has its place too.
        let mut w = Walk::new(SMALL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.desk().v.meter.file = Some(file.clone());
        w.go(Route::Stats).await;
        rests(&mut w).await;
        w.click("All time");
        rests(&mut w).await;
        w.save(&shot("small-0"));
        w.scroll_to("Top songs", 190.).await;
        w.save(&shot("small-1"));
        w.scroll_to("By hour", 60.).await;
        w.save(&shot("small-2"));
        w.scroll_to("Day by day", 60.).await;
        w.save(&shot("small-3"));
        w.scroll_to("Clear", 300.).await;
        w.click("Listening history");
        rests(&mut w).await;
        w.save(&shot("small-4"));
        w.tap(Key::Escape);
        rests(&mut w).await;
        // Whoever deletes everything deletes this too.
        w.click("Clear");
        w.wait().await;
        w.save(&shot("small-5"));
        w.click("Clear");
        rests(&mut w).await;
        assert!(!history::beside(&file).exists(), "{tag}");
        w.desk().v.meter.file = None
    }
    _ = std::fs::remove_dir_all(&dir);
    css::set_skin(Skin::Glass);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_song_has_a_map() {
    let all = lab::fixture::all_tracks();
    for (skin, tag) in skins() {
        let shot = |s: &str| format!("recap-{tag}-map-{s}");
        let (mut w, _) = kitchen(skin, NORMAL, false).await;
        // The way there is the window with the credits.
        w.app.0.open_credits(&mut w.host.ctx, all[8].clone());
        rests(&mut w).await;
        w.save(&shot("0-credits"));
        w.click("Song map");
        w.frames(7);
        w.save(&shot("1-comes"));
        rests(&mut w).await;
        w.save(&shot("2-people"));
        assert!(there(&w, "Related songs") && w.desk().v.credits.is_none(), "{tag}");
        w.click("Look for related songs");
        w.frames(10);
        w.save(&shot("3-asks"));
        rests(&mut w).await;
        rests(&mut w).await;
        w.save(&shot("4-songs"));
        assert!(there(&w, "Samples") && there(&w, "Covers") && !there(&w, "Related songs"), "{tag}");
        // The list of covers opens in full, and closes again.
        let covers = "Covers: Show all 9";
        w.scroll_to("Covers", 200.).await;
        w.click(covers);
        w.frames(5);
        w.save(&shot("5-opens"));
        rests(&mut w).await;
        w.save(&shot("6-all"));
        w.scroll_to("Covers: Show less", 500.).await;
        w.click("Covers: Show less");
        rests(&mut w).await;
        assert!(w.node(covers).is_some(), "{tag}");
        // A cover of a line plays the song from there, and the map stays.
        w.scroll_up().await;
        w.click(&format!("Play {}", all[4].title));
        rests(&mut w).await;
        w.save(&shot("7-plays"));
        assert_eq!(w.desk().audio.now_playing.as_ref().map(|t| t.uri.clone()), Some(all[4].uri.clone()), "{tag}");
        assert!(w.desk().v.sheet.is_some(), "{tag}");
        // The line itself leads to the song. Seen again, the map has everything at once.
        w.click(&format!("{}, {}, 1974", all[4].title, all[4].artist_names));
        rests(&mut w).await;
        assert!(w.desk().v.sheet.is_none() && w.desk().route.uri() == all[4].uri, "{tag}: {:?}", w.desk().route);
        w.app.0.open_credits(&mut w.host.ctx, all[8].clone());
        w.wait().await;
        w.click("Song map");
        rests(&mut w).await;
        assert!(there(&w, "Samples") && !there(&w, "Related songs"), "{tag}");
        // One that is not on Spotify is searched for.
        w.click("Platform Nine at Night, The Lost Property Office, 1968");
        rests(&mut w).await;
        assert!(matches!(&w.desk().route, Route::Search(q) if q.starts_with("Platform Nine")), "{tag}");
        if skin == Skin::Apple {
            w.desk().extra.appearance = Appearance::Light;
            w.go(Route::home()).await;
            w.app.0.open_credits(&mut w.host.ctx, all[8].clone());
            w.wait().await;
            w.click("Song map");
            rests(&mut w).await;
            w.save(&shot("7-light"));
            w.tap(Key::Escape);
            w.frames(40);
            w.desk().extra.appearance = Appearance::Dark
        }
        // Without an answer it can be asked again, and there may be nothing to tell.
        for (song, says, name) in [(&all[2], "Retry", "8-no-answer"), (&all[1], "Related songs", "9-nothing")] {
            w.app.0.open_credits(&mut w.host.ctx, song.clone());
            w.wait().await;
            w.click("Song map");
            rests(&mut w).await;
            w.click("Look for related songs");
            rests(&mut w).await;
            rests(&mut w).await;
            w.save(&shot(name));
            assert!(there(&w, says) && w.find("Look for related songs").is_none(), "{tag}: {name}");
            w.tap(Key::Escape);
            w.frames(40)
        }

        // Below each other where the window is small.
        let mut w = Walk::new(SMALL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.wait().await;
        w.app.0.open_credits(&mut w.host.ctx, all[8].clone());
        rests(&mut w).await;
        w.save(&shot("small-0"));
        w.click("Song map");
        rests(&mut w).await;
        w.save(&shot("small-1"));
        w.scroll_to("Look for related songs", 200.).await;
        w.click("Look for related songs");
        rests(&mut w).await;
        rests(&mut w).await;
        w.scroll_to("Samples", 130.).await;
        w.save(&shot("small-2"))
    }
    css::set_skin(Skin::Glass);
}
