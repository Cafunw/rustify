//! Walks: what goes on while the window is minimised or in the tray.
use super::*;

/// What cannot wait for the window is dealt with at once, and nothing large waits for it.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_hidden_window_keeps_up() {
    let dir = std::env::temp_dir().join(format!("rustify-walk-away-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut w = Walk::playing(NORMAL).await;
    w.desk().v.keep.dir = Some(dir.clone());
    w.desk().v.keep.on = true;
    w.go(list("m_road")).await;
    let page = w.desk().pages[&list("m_road")].clone();
    let uri = "spotify:prerelease:later";
    w.desk().extra.pre_saved.push(coming::Waiting { uri: uri.into(), title: "Later".into(), at: 9_000_000_000, ..Default::default() });
    w.wait().await;

    let d = w.desk();
    d.v.keep.forget("spotify:playlist:m_road");
    let _ = std::fs::remove_file(dir.join("m_road.json"));
    let holders = Arc::strong_count(&page);
    d.art.away = true;
    d.jobs.send(Event::Care(crate::care::News::Seen(page.clone(), Some("new".into()))));
    d.jobs.send(Event::Announced(vec![rustify_core::prerelease::Announced { uri: uri.into(), at: Some(9_100_000_000), ..Default::default() }]));
    d.drop_pictures();
    assert!(d.v.keep.has("spotify:playlist:m_road", 0).is_some(), "it is known what is in the playlist");
    assert_eq!(d.extra.pre_saved[0].at, 9_100_000_000, "the day has moved");
    let start = Instant::now();
    while Arc::strong_count(&page) > holders || !dir.join("m_road.json").exists() {
        assert!(start.elapsed().as_secs() < 5, "the page is still there");
        std::thread::sleep(Duration::from_millis(10))
    }

    // One song after the other, without a frame in between.
    let Page::List(l) = &*page else { panic!("a playlist") };
    let songs = &l.tracks[..3];
    d.extra.spare_days = 1;
    assert!(songs.iter().all(|t| !d.heard_lately(t)));
    for t in songs {
        d.v.meter.counted = Some(stats::Piece { at: rustify_player::now_secs(), ..stats::Piece::of(t) });
        d.count_listening()
    }
    assert!(songs.iter().all(|t| d.heard_lately(t)), "each of them was heard");
    let _ = std::fs::remove_dir_all(&dir);
}
