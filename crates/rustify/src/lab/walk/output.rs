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
            w.click("Speakers");
            w.wait().await;
            assert!(!w.desk().extra.is_exclusive() && w.desk().audio.exclusive.is_none());
            let id = w.node(switch).unwrap().id;
            w.host.ctx.focus_with_keys(id);
            w.tap(Key::Enter);
            let screen = w.host.ctx.screen;
            let side = rect(screen.right() - 420., screen.bottom() - 420., 420., 420.);
            w.strip(&format!("output-{tag}-4-refused"), side, 48, 6);
            // A panel that is too low for the outputs and the card has its words below the edge.
            assert_eq!(w.desk().v.exclusive_low, size == SMALL, "{tag}");
            if size == SMALL {
                let told = |w: &Walk| w.host.ctx.toast_texts().any(|t| t.starts_with("Another program is using this output"));
                for _ in 0..200 {
                    if told(&w) {
                        break;
                    }
                    w.frames(1);
                    tokio::time::sleep(Duration::from_millis(10)).await
                }
                assert!(told(&w), "{tag}: nobody says why");
                w.frames(20);
                w.save(&format!("output-{tag}-4-told"))
            }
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
            w.click("System default");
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

/// Headphones by their model: looked for, chosen with the mouse and the keys, switched off, taken back and removed.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn headphones_by_model() {
    let label = "Headphone correction";
    for (skin, tag) in skins() {
        for size in [NORMAL, SMALL] {
            let tag = if size == SMALL { format!("{tag}-small") } else { tag.to_owned() };
            let y = if size == SMALL { 230. } else { 430. };
            let mut w = Walk::new(size).await;
            w.app.0.set_skin(&mut w.host.ctx, skin);
            play_sound(&mut w, "water").await;
            w.go(Route::Settings).await;
            w.scroll_to("Headphone correction: Choose headphones", y).await;
            w.save(&format!("headphones-{tag}"));
            assert!(w.find(label).is_none(), "nothing to switch yet");
            w.click("Headphone correction: Choose headphones");
            w.wait().await;
            w.save(&format!("headphones-{tag}-list"));
            w.text("hd600");
            w.wait().await;
            w.save(&format!("headphones-{tag}-found"));
            let first = w.host.ctx.access_nodes().iter().find(|n| n.label.contains(", oratory1990")).map(|n| n.label.clone());
            assert_eq!(first.as_deref(), Some("Sennheiser HD 600, oratory1990"));
            w.tap(Key::Enter);
            w.frames(2);
            w.wait().await;
            w.wait().await;
            let own = w.desk().extra.eq_headphones.clone().expect("the filters");
            assert_eq!((own.name.as_str(), own.by.as_str(), own.correction.filters.len()), ("Sennheiser HD 600", "oratory1990", 5));
            assert_eq!(w.desk().player.equalizer().live().filters, 5, "they are heard without the equalizer");
            w.save(&format!("headphones-{tag}-used"));
            w.tap(Key::Escape);
            w.wait().await;
            w.save(&format!("headphones-{tag}-row"));

            // Another one with the arrows, over the first.
            w.click("Headphone correction: Sennheiser HD 600");
            w.wait().await;
            w.text("sony");
            w.wait().await;
            w.tap(Key::Down);
            w.tap(Key::Enter);
            w.wait().await;
            w.wait().await;
            let name = w.desk().extra.eq_headphones.clone().unwrap().name;
            assert!(name.starts_with("Sony") && w.host.ctx.access_nodes().iter().filter(|n| n.label.starts_with("Sony")).nth(1).is_some_and(|n| n.label.starts_with(&name)), "{name}");
            w.tap(Key::Escape);
            w.wait().await;
            w.click(label);
            w.wait().await;
            assert_eq!(w.desk().player.equalizer().live().filters, 0);
            w.save(&format!("headphones-{tag}-off"));
            w.scroll_to("Undo", 200.).await;
            w.click("Undo");
            w.wait().await;
            assert_eq!(w.desk().player.equalizer().live().filters, 5);

            w.scroll_to(&format!("{label}: {name}"), y).await;
            w.click(&format!("{label}: {name}"));
            w.wait().await;
            w.click("Remove");
            w.wait().await;
            assert!(w.desk().extra.eq_headphones.is_none());
            w.scroll_to("Undo", 200.).await;
            w.click("Undo");
            w.wait().await;
            assert_eq!(w.desk().extra.eq_headphones.as_ref().unwrap().name, name, "and back");

            // Without a list there is a way to ask again.
            w.scroll_to(&format!("{label}: {name}"), y).await;
            w.click(&format!("{label}: {name}"));
            w.wait().await;
            w.desk().v.headphones.forget();
            w.frames(30);
            w.save(&format!("headphones-{tag}-missed"));
            w.click("Try again");
            w.wait().await;
            assert!(w.find("Try again").is_none());
            w.tap(Key::Escape);
            w.wait().await;
            assert!(!w.host.ctx.popup_open(Desk::headphones_id()));
        }
    }
}

/// The voice is turned down with its switch, its keys and its slider, and the player tells that it is.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn singing_along() {
    for (skin, tag) in skins() {
        for size in [NORMAL, SMALL] {
            let tag = if size == SMALL { format!("{tag}-small") } else { tag.to_owned() };
            let mut w = Walk::new(size).await;
            w.app.0.set_skin(&mut w.host.ctx, skin);
            play_on_sides(&mut w, "water", 2).await;
            let live = |w: &mut Walk| w.desk().player.equalizer().live().voice;
            assert!(!w.desk().sings() && live(&mut w) == 0.);
            // From the menu of the player, where it also is seen.
            w.click("More controls");
            w.wait().await;
            w.save(&format!("sing-{tag}-menu"));
            w.click("Sound");
            w.wait().await;
            w.click("Sing along");
            w.wait().await;
            assert!(w.desk().sings() && live(&mut w) == 1., "{}", live(&mut w));
            if w.node("Key").is_none() {
                w.click("More controls");
                w.wait().await;
                w.click("Sound");
                w.wait().await;
            }
            w.save(&format!("sing-{tag}-on"));
            w.click("Key");
            w.wait().await;
            w.save(&format!("sing-{tag}-gone"));
            let a = w.node("Voice").expect("a slider").rect;
            w.at(vec2(a.left() + 6., a.center().y));
            w.events(&[E::PointerDown]);
            for n in 1..=8 {
                w.at(vec2(a.left() + a.width() * 0.05 * n as f32, a.center().y));
                w.frames(2)
            }
            w.wait().await;
            let resting = live(&mut w);
            assert!((resting - 0.6).abs() < 0.08, "it is heard while the pointer rests: {resting}");
            w.save(&format!("sing-{tag}-some"));
            w.events(&[E::PointerUp]);
            w.wait().await;
            let id = w.node("Voice").expect("a slider").id;
            w.host.ctx.set_focus(Some(id));
            w.tap(Key::Right);
            w.wait().await;
            assert!(live(&mut w) < resting, "an arrow moves it");
            // The switch next to it, and the keys.
            w.click("Sing along");
            w.wait().await;
            assert!(!w.desk().sings() && live(&mut w) == 0.);
            w.tap(Key::Escape);
            w.wait().await;
            let held = Modifiers { alt: true, shift: true, ..Default::default() };
            w.events(&[E::Modifiers(held), E::Key(Key::Char('v')), E::Modifiers(Modifiers::default())]);
            w.wait().await;
            assert!(w.desk().sings() && (live(&mut w) - resting).abs() < 0.1, "as it was before");
            w.save(&format!("sing-{tag}-bar"));
            // With a song that is the same on both sides it says why nothing happens.
            play_sound(&mut w, "harbor").await;
            assert!(w.desk().audio.one_sided && live(&mut w) == 0.);
            if w.node("Key").is_none() {
                w.click("More controls");
                w.wait().await;
                w.click("Sound");
                w.wait().await;
            }
            w.click("Key");
            w.wait().await;
            w.save(&format!("sing-{tag}-one"));
            assert!(w.node("Voice").is_some());
        }
    }
}
