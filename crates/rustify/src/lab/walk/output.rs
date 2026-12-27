//! Walks: the output and the voice.
use super::*;
use rustify_player::{Exclusive, Refusal};

/// An output for Rustify alone: by hand and with the keys, one that another program has, and every one with its own switch.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn an_output_of_its_own() {
    let switch = "Exclusive mode";
    for (skin, tag) in skins() {
        for size in [NORMAL, SMALL] {
            let tag = if size == SMALL { format!("{tag}-small") } else { tag.to_owned() };
            let mut w = Walk::new(size).await;
            w.app.0.set_skin(&mut w.host.ctx, skin);
            w.desk().player.set_volume(1.);
            w.go(Route::home()).await;
            w.desk().v.pane = Pane::AudioOutput;
            w.desk().jobs.outputs();
            w.wait().await;
            w.wait().await;
            assert_eq!(w.desk().extra.output_id(), None);
            w.save(&format!("output-{tag}-1-shared"));
            let place = w.find(switch).expect("a switch");
            w.press(place);
            w.at(vec2(300., 40.));
            w.wait().await;
            assert!(w.desk().extra.is_exclusive());
            w.save(&format!("output-{tag}-2-waits"));
            play_sound(&mut w, "water").await;
            w.wait().await;
            assert_eq!(w.desk().audio.exclusive, Some(Exclusive::Held { rate: 44_100, bits: 24, volume: 1. }));
            w.save(&format!("output-{tag}-3-plays"));
            // Another output has a switch of its own, and there somebody else was first.
            if size == NORMAL {
                w.click("Speakers")
            } else {
                // It is further down in the list.
                w.desk().pick_output(Some("Speakers".into()))
            }
            w.wait().await;
            assert!(!w.desk().extra.is_exclusive() && w.desk().audio.exclusive.is_none());
            let id = w.node(switch).unwrap().id;
            w.host.ctx.focus_with_keys(id);
            w.tap(Key::Enter);
            let screen = w.host.ctx.screen;
            let side = rect(screen.right() - 420., screen.bottom() - 420., 420., 420.);
            w.strip(&format!("output-{tag}-4-refused"), side, 48, 6);
            w.wait().await;
            w.wait().await;
            assert_eq!(w.desk().audio.exclusive, Some(Exclusive::Refused(Refusal::InUse)));
            assert!(w.desk().audio.is_playing(), "it plays all the same");
            w.save(&format!("output-{tag}-5-refused"));
            // With the panel gone it is said once.
            w.host.ctx.set_focus(None);
            w.desk().v.pane = Pane::Queue;
            w.desk().v.refused = None;
            w.wait().await;
            w.save(&format!("output-{tag}-6-said"));
            assert_eq!(w.desk().v.refused, Some(Refusal::InUse));
            w.desk().v.pane = Pane::AudioOutput;
            w.wait().await;
            if size == NORMAL {
                w.click("System default")
            } else {
                w.desk().pick_output(None)
            }
            w.wait().await;
            w.wait().await;
            assert!(w.desk().extra.is_exclusive() && w.desk().extra.exclusive_outputs.len() == 2);
            assert!(matches!(w.desk().audio.exclusive, Some(Exclusive::Held { .. })));
            // The way of the sound says it too.
            let line = "Signal path: Local file, Lossless";
            if let Some(p) = w.find(line) {
                w.at(p);
                w.click(line);
                w.wait().await;
                w.save(&format!("output-{tag}-7-path"));
                assert!(w.host.ctx.access_nodes().iter().any(|n| n.label.ends_with("44.1 kHz, 24-bit, exclusive")));
                w.tap(Key::Escape);
                w.wait().await;
            }
            w.click(switch);
            w.wait().await;
            w.wait().await;
            assert!(!w.desk().extra.is_exclusive() && w.desk().audio.exclusive.is_none() && w.desk().audio.is_playing());
            // The search of the settings finds it.
            w.go(Route::Settings).await;
            w.desk().v.settings_query = "exclusive".into();
            w.wait().await;
            w.save(&format!("output-{tag}-8-search"));
        }
    }
    css::set_skin(Skin::Glass);
}
