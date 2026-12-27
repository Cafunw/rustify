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
async fn rests(w: &mut Walk) {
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
