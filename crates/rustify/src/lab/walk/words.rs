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
