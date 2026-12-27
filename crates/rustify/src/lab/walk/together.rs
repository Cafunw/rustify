//! Walks: listening with others.
use super::*;
use rust_glass::context::HostCommand;
use rustify_core::sharing::Invitation;

/// The text that was put on the clipboard last.
fn copied(w: &Walk) -> String {
    w.host.ctx.host_commands.iter().rev().find_map(|c| if let HostCommand::Copy(s) = c { Some(s.clone()) } else { None }).unwrap_or_default()
}
fn told(w: &Walk, words: &str) -> bool {
    w.host.ctx.toast_texts().any(|t| t.contains(words))
}
/// The window in the middle.
fn middle(w: &Walk, tall: f32) -> Rect {
    Rect::from_center_size(w.host.ctx.screen.center(), vec2(600., tall))
}

/// The link into a playlist and the people in it are in a window that its menu opens.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn playlists_are_shared_with_others() {
    for (skin, tag) in skins() {
        for size in [NORMAL, SMALL] {
            let (mut w, _) = kitchen(skin, size, false).await;
            let shot = |s: &str| format!("29-share-{tag}{}-{s}", if size == SMALL { "-small" } else { "" });
            w.save(&shot("page"));
            w.click("More options");
            w.frames(40);
            w.save(&shot("menu"));
            w.click("Invite collaborators");
            let at = middle(&w, 480.);
            w.strip(&shot("strip-open"), at, 24, 4);
            w.wait().await;
            w.save(&shot("people"));
            // What the listener is not: only others can go.
            assert!(w.find("Remove Ida").is_some() && w.find("Remove Mira").is_none(), "{tag}");

            // Nothing is asked for before the button, and one link does for all.
            assert!(copied(&w).is_empty(), "{tag}");
            w.click("Copy link");
            w.frames(6);
            w.wait().await;
            w.frames(30);
            let link = copied(&w);
            assert_eq!(rustify_core::sharing::invitation(&link), Some(Invitation::List { uri: "spotify:playlist:m_kitchen".into(), token: "9f1c04de77ab".into() }), "{tag}");
            assert!(told(&w, "Invitation link copied"), "{tag}");
            w.save(&shot("copied"));
            w.click("Copy again");
            assert_eq!(copied(&w), link, "{tag}");

            // Somebody goes, after a question.
            w.click("Remove Tomas Berg");
            w.strip(&shot("strip-ask"), at, 18, 3);
            w.click("Cancel");
            w.frames(30);
            w.click("Remove Tomas Berg");
            w.frames(30);
            w.save(&shot("ask"));
            w.click("Remove");
            for _ in 0..200 {
                if w.find("Remove Ida").is_some() && w.desk().pages.get(&list("m_kitchen")).is_some_and(|p| matches!(p.as_ref(), Page::List(l) if l.people.len() == 4)) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
                w.frames(1)
            }
            w.strip(&shot("strip-gone"), at, 24, 4);
            w.frames(30);
            assert!(w.find("Remove Tomas Berg").is_none(), "{tag}");
            // Spotify may say no, and then they stay.
            let whole = "Remove Loop Collective, the whole crew of it";
            w.click(whole);
            w.frames(30);
            w.click("Remove");
            w.wait().await;
            w.frames(20);
            assert!(told(&w, "did not take them out") && w.find(whole).is_some(), "{tag}");
            w.tap(Key::Escape);
            w.frames(60);
            assert!(w.desk().v.sheet.is_none(), "{tag}");
            w.save(&shot("after"));
        }
    }
    css::set_skin(Skin::Glass);
}
/// Links into playlists and Blends are opened like other links, and joined only with a button.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn invitations_are_taken() {
    for (skin, tag) in skins() {
        let (mut w, _) = kitchen(skin, NORMAL, false).await;
        w.desk().v.edits_are_saved = true;
        let shot = |s: &str| format!("29-join-{tag}-{s}");
        // As it comes from the clipboard into the search field.
        w.key(Key::Char('k'), true, false);
        w.wait().await;
        w.text("https://open.spotify.com/playlist/friends9?si=1&pt=0a1b2c");
        w.frames(30);
        w.wait().await;
        w.frames(30);
        w.save(&shot("list"));
        assert!(w.desk().v.query.is_empty() && w.find("Join").is_some(), "{tag}");
        w.click("Join");
        w.frames(4);
        w.save(&shot("list-waits"));
        w.wait().await;
        w.frames(60);
        assert_eq!(w.uri(), "spotify:playlist:friends9", "{tag}");
        assert!(w.desk().saved("spotify:playlist:friends9") && w.desk().v.sheet.is_none(), "{tag}");
        w.save(&shot("list-joined"));

        // One that is over says so.
        let ctx = &mut w.host.ctx;
        w.app.0.open(ctx, "https://open.spotify.com/playlist/friends9b?pt=over");
        w.wait().await;
        w.click("Join");
        w.wait().await;
        w.frames(20);
        w.save(&shot("list-over"));
        assert!(w.find("Join").is_none(), "{tag}");
        w.click("Open playlist");
        w.wait().await;
        assert_eq!(w.uri(), "spotify:playlist:friends9b", "{tag}");

        for (link, name, open) in [("https://spotify.link/AbCdE", "short", true), ("spotify:blend:taste-match:four", "blend", true), ("spotify:blend:taste-match:full", "blend-full", false), ("spotify:blend:taste-match:mine", "blend-mine", false), ("spotify:blend:taste-match:gone", "blend-gone", false)] {
            let ctx = &mut w.host.ctx;
            w.app.0.open(ctx, link);
            w.frames(3);
            w.wait().await;
            w.wait().await;
            w.frames(40);
            w.save(&shot(name));
            assert_eq!(w.find("Join").is_some(), open, "{tag} {name}");
            if name != "blend" {
                w.tap(Key::Escape);
                w.frames(60);
                continue;
            }
            w.click("Join");
            w.wait().await;
            w.wait().await;
            assert_eq!(w.uri(), "spotify:playlist:blend", "{tag}");
        }

        // A new Blend begins with the other new playlists.
        w.click(if skin == Skin::Spotify { "Create" } else { "Create playlist or folder" });
        w.frames(40);
        w.save(&shot("create"));
        w.click("Blend with friends");
        w.wait().await;
        w.click("Copy link");
        w.wait().await;
        w.frames(40);
        assert!(copied(&w).contains("/blend/taste-match/"), "{tag}");
        w.save(&shot("new-blend"));
    }
    css::set_skin(Skin::Glass);
}

/// The whole name of the control that begins like this.
fn beginning(w: &Walk, words: &str) -> String {
    w.host.ctx.access_nodes().iter().rev().find(|n| n.label.starts_with(words) && n.role != Role::Heading).unwrap_or_else(|| panic!("nothing begins with {words:?}")).label.clone()
}
/// Whether these words are in the window, as a title or on a control.
fn reads(w: &Walk, words: &str) -> bool {
    w.host.ctx.access_nodes().iter().any(|n| n.label == words && w.host.ctx.screen.contains(n.rect.center()))
}
fn opened(w: &Walk) -> String {
    w.host.ctx.host_commands.iter().rev().find_map(|c| if let HostCommand::OpenUrl(s) = c { Some(s.clone()) } else { None }).unwrap_or_default()
}
/// The dates on the page of an artist lead to all of them and to the page of each, and that to the tickets.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn artists_say_where_they_play() {
    for (skin, tag) in skins() {
        for size in [NORMAL, SMALL] {
            let (mut w, _) = kitchen(skin, size, false).await;
            let shot = |s: &str| format!("51-tour-{tag}{}-{s}", if size == SMALL { "-small" } else { "" });
            w.go(Route::item("spotify:artist:vera")).await;
            w.frames(30);
            w.scroll_to("On tour", 200.).await;
            w.save(&shot("shelf"));
            w.click("On tour");
            w.wait().await;
            w.frames(40);
            assert_eq!(w.desk().route, Route::Tour("spotify:artist:vera".into(), String::new()), "{tag}");
            w.save(&shot("dates"));
            w.click(&beginning(&w, "Bergen, "));
            w.wait().await;
            w.frames(40);
            assert_eq!(w.desk().route, Route::Concert("spotify:concert:vera1".into()), "{tag}");
            w.save(&shot("concert"));
            // Nothing opens by itself.
            assert!(opened(&w).is_empty(), "{tag}");
            w.click("Get tickets");
            assert_eq!(opened(&w), "https://tickets.example/vera1/19", "{tag}");
            w.click("Copy link");
            assert_eq!(copied(&w), "https://open.spotify.com/concert/vera1", "{tag}");
            w.scroll_to("More concerts", 300.).await;
            w.save(&shot("lineup"));

            // One that does not take place sells nothing, and one without tickets has no empty list of them.
            w.go(Route::link("https://open.spotify.com/concert/vera3").unwrap()).await;
            w.frames(40);
            w.save(&shot("canceled"));
            assert!(w.find("Get tickets").is_none() && reads(&w, "Tickets"), "{tag}");
            w.go(Route::Concert("spotify:concert:vera4".into())).await;
            assert!(w.find("Get tickets").is_none() && !reads(&w, "Tickets"), "{tag}");
            // Nobody hears about concerts that nobody knows.
            w.go(Route::item("spotify:artist:teo")).await;
            w.frames(20);
            assert!(w.find("On tour").is_none(), "{tag}");
        }
    }
    css::set_skin(Skin::Glass);
}
/// The events near a town, which the listener types in and can take back.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_town_has_its_events() {
    for (skin, tag) in skins() {
        for size in [NORMAL, SMALL] {
            let (mut w, _) = kitchen(skin, size, false).await;
            let shot = |s: &str| format!("51-town-{tag}{}-{s}", if size == SMALL { "-small" } else { "" });
            w.go(Route::Search(String::new())).await;
            w.frames(30);
            w.save(&shot("browse"));
            w.click("Live events");
            w.wait().await;
            w.frames(40);
            w.save(&shot("none"));
            assert!(w.desk().route == Route::Concerts && w.desk().v.concerts.is_quiet(), "{tag}: nothing is asked without a town");

            w.click("Search for a town");
            w.text("os");
            tokio::time::sleep(Duration::from_millis(400)).await;
            w.frames(40);
            w.wait().await;
            w.frames(40);
            w.save(&shot("found"));
            w.tap(Key::Enter);
            w.strip(&shot("strip-comes"), w.host.ctx.screen, 42, 6);
            w.wait().await;
            w.frames(60);
            assert_eq!(w.desk().extra.town.as_ref().map(|t| t.whole.as_str()), Some("Oslo, Oslo, Norway"), "{tag}");
            w.save(&shot("events"));
            assert!(reads(&w, "Picked for you"), "{tag}");

            // Fewer days have fewer of them.
            w.click("Next 7 days");
            w.frames(4);
            w.wait().await;
            w.frames(40);
            w.save(&shot("week"));
            assert!(w.desk().v.concerts.many() <= 3, "{tag}");
            w.click("Any date");
            w.frames(4);
            w.wait().await;
            // The rest comes when the end is close.
            for _ in 0..30 {
                let edge = w.margin();
                w.at(edge);
                w.events(&[E::Scroll(vec2(0., -600.))]);
                w.frames(6);
                w.wait().await
            }
            assert_eq!(w.desk().v.concerts.many(), 33, "{tag}");
            w.frames(30);
            w.save(&shot("end"));

            // The town goes along to the dates of an artist.
            w.go(Route::item("spotify:artist:vera")).await;
            w.frames(20);
            w.scroll_to("On tour", 200.).await;
            w.click("On tour");
            w.wait().await;
            w.frames(40);
            assert!(reads(&w, "Near Oslo"), "{tag}");
            w.save(&shot("near"));
            w.click("All live events there");
            w.wait().await;
            w.scroll_up().await;

            // A town where the answer cannot be read, and one with nothing in it.
            for (name, again, shows) in [("berl", true, "trouble"), ("bern", false, "empty")] {
                w.click("Change town");
                w.frames(30);
                w.text(name);
                tokio::time::sleep(Duration::from_millis(400)).await;
                w.frames(40);
                w.wait().await;
                w.frames(30);
                w.tap(Key::Enter);
                w.frames(4);
                w.wait().await;
                w.frames(40);
                w.save(&shot(shows));
                assert!(reads(&w, "Try again") == again && w.desk().v.concerts.many() == 0, "{tag} {name}");
            }
            w.click("Forget town");
            w.frames(40);
            assert!(w.desk().extra.town.is_none() && w.find("Search for a town").is_some(), "{tag}");
        }
    }
    css::set_skin(Skin::Glass);
}
