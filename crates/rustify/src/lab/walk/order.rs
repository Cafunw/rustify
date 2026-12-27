//! Walks: the order of a playlist.
use super::*;

fn fitting(w: &mut Walk, name: &str) -> (usize, usize) {
    let songs = titled(w, name);
    let tempos = songs.iter().map(|t| w.app.0.tempo(&t.uri));
    (rustify_core::order::judge(tempos).0, songs.len())
}
fn titled(w: &mut Walk, name: &str) -> Vec<Track> {
    w.desk().pages[&list(name)].playback().expect("songs").2.to_vec()
}
/// Opens the smart order from the menu of the page.
async fn open_order(w: &mut Walk, name: &str) {
    let (uri, title) = (list(name).uri().to_owned(), match &**w.desk().pages.get(&list(name)).expect("a page") {
        Page::List(l) => l.title.clone(),
        _ => panic!(),
    });
    let app = &mut w.app.0;
    app.popup(&mut w.host.ctx, Menu::Details(uri, title, true));
    w.wait().await;
    w.click("Playlist tools");
    w.wait().await;
    w.click("Smart order");
}
/// A playlist is put in an order in which its songs fit, seen before it is saved, and taken back.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn songs_are_put_in_a_smart_order() {
    for (skin, tag) in skins() {
        let (mut w, before) = kitchen(skin, NORMAL, false).await;
        let shot = |s: &str| format!("e7-smart-{tag}-{s}");
        w.desk().extra.playlist_sort.insert(list("m_kitchen").uri().into(), PlaylistSortSetting::new(PlaylistSort::Title));
        open_order(&mut w, "m_kitchen").await;
        // The songs go to their new places before the eyes.
        for f in 0..90 {
            w.frames(1);
            if f % 15 == 4 {
                w.save(&shot(&format!("opens-{f:02}")))
            }
        }
        w.wait().await;
        w.save(&shot("there"));
        assert_eq!(titles(&mut w, "m_kitchen"), before, "{tag}: nothing is changed yet");
        let (now, all) = fitting(&mut w, "m_kitchen");
        // The order as it is, and back.
        w.click("Order now");
        w.frames(8);
        w.save(&shot("goes-back"));
        w.wait().await;
        w.save(&shot("now"));
        w.click("Smart order");
        w.wait().await;
        // The first one stays, on request.
        w.click("Keep the first song");
        w.wait().await;
        w.save(&shot("first"));
        w.click("Save order");
        w.wait().await;
        let kept = titles(&mut w, "m_kitchen");
        assert_eq!(kept[0], before[0], "{tag}");
        assert_ne!(kept, before, "{tag}");
        let (then, _) = fitting(&mut w, "m_kitchen");
        assert!(then > now && then * 2 > all, "{tag}: {now} and {then} of {all}");
        assert!(w.desk().v.sheet.is_none(), "{tag}: it is closed");
        assert_eq!(w.desk().playlist_sort_for(list("m_kitchen").uri(), false).key, PlaylistSort::Custom, "{tag}: it is seen");
        w.save(&shot("saved"));
        control(&mut w, 'z');
        w.frames(60);
        assert_eq!(titles(&mut w, "m_kitchen"), before, "{tag}: taken back");

        // With the keyboard, and once more it has nothing to do.
        w.app.0.open_arrange(&mut w.host.ctx, list("m_kitchen").uri(), "Kitchen radio");
        w.wait().await;
        for _ in 0..12 {
            if w.on() == "Save order" { break }
            w.tap(Key::Tab)
        }
        assert_eq!(w.on(), "Save order", "{tag}");
        w.tap(Key::Enter);
        w.wait().await;
        assert_ne!(titles(&mut w, "m_kitchen"), before, "{tag}");
        w.app.0.open_arrange(&mut w.host.ctx, list("m_kitchen").uri(), "Kitchen radio");
        w.wait().await;
        w.save(&shot("again"));
        let held = titles(&mut w, "m_kitchen");
        w.tap(Key::Escape);
        w.wait().await;
        assert!(w.desk().v.sheet.is_none() && titles(&mut w, "m_kitchen") == held, "{tag}");

        // It is next to Mix, once that is on.
        assert!(w.find("Smart order").is_none(), "{tag}");
        w.scroll_up().await;
        w.click("Mix");
        w.frames(5);
        w.save(&shot("mix-05"));
        w.wait().await;
        w.save(&shot("mix"));
        w.click("Smart order");
        w.wait().await;
        assert!(w.desk().v.sheet.is_some(), "{tag}");
    }
    css::set_skin(Skin::Glass);
}
/// Three thousand songs, and a small window.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_long_list_is_put_in_order() {
    for (skin, tag) in skins() {
        let mut w = Walk::new(SMALL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.desk().v.edits_are_saved = true;
        let route = Route::item(BAD_HUGE);
        w.go(route.clone()).await;
        let before = w.desk().pages[&route].playback().expect("songs").2.to_vec();
        w.app.0.open_arrange(&mut w.host.ctx, BAD_HUGE, "Everything, shuffled");
        for _ in 0..200 {
            w.wait().await;
            if w.host.ctx.access_nodes().iter().any(|n| n.label == "Save order" && !n.disabled) { break }
        }
        w.save(&format!("e7-smart-{tag}-long"));
        let began = Instant::now();
        w.click("Save order");
        w.frames(1);
        let took = began.elapsed();
        w.wait().await;
        let after = w.desk().pages[&route].playback().expect("songs").2.to_vec();
        assert!(after.len() == before.len() && after.iter().map(|t| &t.uri).ne(before.iter().map(|t| &t.uri)), "{tag}");
        println!("{tag}: the frame that saves it took {took:?}");
        w.save(&format!("e7-smart-{tag}-long-saved"));
    }
    css::set_skin(Skin::Glass);
}
