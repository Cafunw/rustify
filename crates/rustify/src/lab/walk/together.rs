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
