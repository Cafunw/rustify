//! Walks: what is done to the sound.
use super::*;

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn same_loudness() {
    let mut w = Walk::new(NORMAL).await;
    play_sound(&mut w, "water").await;
    assert_eq!(w.desk().audio.level, None);
    w.go(Route::Settings).await;
    w.scroll_to("Same loudness for all songs", 200.).await;
    w.click("Same loudness for all songs");
    w.at(vec2(330., 40.));
    w.wait().await;
    w.save("sound-level");
    assert!(w.desk().extra.even_out);
    // The song has no tags, so it is measured while it plays.
    let mut level = None;
    for _ in 0..80 {
        w.wait().await;
        level = w.desk().audio.level;
        if level.is_some_and(|l| (l + 5.).abs() > 0.01) {
            break;
        }
    }
    let level = level.expect("a level");
    assert!((level + 5.).abs() > 0.01 && (-24. ..=12.).contains(&level), "{level}");
    w.click("Same loudness for all songs");
    w.wait().await;
    w.wait().await;
    assert_eq!((w.desk().extra.even_out, w.desk().audio.level), (false, None));
}
