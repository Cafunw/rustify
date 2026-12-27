//! Walks: long menus, and what stands behind a line of them.
use super::*;

/// The widget that is the menu's own, and not a button below it.
fn line(w: &Walk, label: &str) -> Rect {
    w.node(label).unwrap_or_else(|| panic!("no line {label:?}")).rect
}

/// In a small window every entry of the player's menu can be reached: some stand behind a line, and the rest scrolls.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn the_menu_of_the_player_fits_a_small_window() {
    for (skin, tag) in skins() {
        for size in [NORMAL, SMALL] {
            let tag = if size == SMALL { format!("{tag}-small") } else { tag.to_owned() };
            let mut w = Walk::playing(size).await;
            w.app.0.set_skin(&mut w.host.ctx, skin);
            w.wait().await;
            w.click("More controls");
            w.wait().await;
            w.save(&format!("fold-{tag}-1-more"));
            let screen = w.host.ctx.screen;
            let first = line(&w, "Song options");
            assert!(first.top() >= 0., "{tag}: {first:?}");
            // Those further down come with the wheel.
            w.at(first.center());
            w.events(&[E::Scroll(vec2(0., -2000.))]);
            w.wait().await;
            let last = line(&w, "Window");
            assert!(last.bottom() <= screen.bottom(), "{tag}: {last:?} of {screen:?}");
            w.save(&format!("fold-{tag}-2-end"));
            w.press(last.center());
            w.strip(&format!("fold-{tag}-3-turns"), rect((last.left() - 40.).max(0.), (screen.height() - 420.).max(0.), 420., 420.), 16, 2);
            w.wait().await;
            w.save(&format!("fold-{tag}-4-window"));
            for name in ["Full screen", "Visualizer", "Mini player", "Player in its own window"] {
                let r = line(&w, name);
                assert!(r.top() >= 0. && r.bottom() <= screen.bottom(), "{tag} {name}: {r:?}");
            }
            if skin != Skin::Apple {
                // The keyboard goes in, and out again to where it was.
                assert!(w.node("Show playing song").is_none(), "{tag}: only these");
                w.click("Window");
                w.wait().await;
                let id = w.node("Sound").expect("a line").id;
                w.host.ctx.focus_with_keys(id);
                w.wait().await;
                w.tap(Key::Enter);
                w.wait().await;
                w.save(&format!("fold-{tag}-5-sound"));
                let back = w.node("Sound").expect("the way back").id;
                assert!(w.host.ctx.shows_focus(back) && w.node("Signal path").is_some() && w.node("Show playing song").is_none(), "{tag}");
                w.tap(Key::Enter);
                w.wait().await;
                let id = w.node("Sound").expect("a line").id;
                assert!(w.host.ctx.shows_focus(id) && w.node("Show playing song").is_some(), "{tag}");
            }
            w.tap(Key::Escape);
            w.wait().await;
            if w.node("Window").is_some() {
                w.tap(Key::Escape);
                w.wait().await
            }
            assert!(w.node("Window").is_none(), "{tag}: it goes away");
        }
    }
}

/// A song in a playlist of one's own has everything in its menu, a good part of it behind four lines, and songs are
/// still moved from there.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn the_menu_of_a_song_is_folded() {
    for (skin, tag) in skins() {
        for size in [NORMAL, SMALL] {
            let tag = if size == SMALL { format!("{tag}-small") } else { tag.to_owned() };
            let (mut w, before) = kitchen(skin, size, true).await;
            let row = |w: &Walk| w.host.ctx.access_nodes().iter().find(|n| n.label.contains(&before[1]) && n.rect.center().y < w.host.ctx.screen.bottom() - 110.).map(|n| n.rect);
            for _ in 0..8 {
                if row(&w).is_some() {
                    break;
                }
                w.at(w.margin());
                w.events(&[E::Scroll(vec2(0., -60.))]);
                w.wait().await
            }
            let row = row(&w).expect("the second song");
            w.right_press(vec2(row.left() + 90., row.center().y));
            w.wait().await;
            w.save(&format!("fold-song-{tag}-1"));
            for gone in ["Move up", "Move to bottom", "Download to…", "Path from this song", "Copy artist and title"] {
                assert!(w.node(gone).is_none(), "{tag}: {gone}")
            }
            let menu = line(&w, "Add to playlist");
            for (n, (name, inside)) in [("Download", "Download to…"), ("Start from this song", "Path from this song"), ("Share", "Copy artist and title"), ("Move", "Move to bottom")].into_iter().enumerate() {
                // The page of Music has a button of this name too.
                if n == 2 {
                    w.at(vec2(menu.center().x, w.host.ctx.screen.center().y));
                    w.events(&[E::Scroll(vec2(0., -2000.))]);
                    w.wait().await
                }
                w.click(name);
                w.wait().await;
                let r = line(&w, inside);
                assert!(r.top() >= 0. && r.bottom() <= w.host.ctx.screen.bottom(), "{tag} {inside}: {r:?}");
                w.save(&format!("fold-song-{tag}-{}", n + 2));
            }
            w.click("Move down");
            w.wait().await;
            let after = titles(&mut w, "m_kitchen");
            assert_eq!((&after[1], &after[2]), (&before[2], &before[1]), "{tag}: it moved");
            assert!(w.desk().v.menu.is_none(), "{tag}");
        }
    }
}
