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
/// How much the songs `a` and `b` have in common, from what the page knows of them.
fn goes(w: &mut Walk, a: &Track, b: &Track) -> rustify_core::order::Fit {
    let [a, b] = [a, b].map(|t| w.app.0.tempo(&t.uri).cloned().expect("a tempo"));
    rustify_core::order::fit(&a, &b)
}
/// The room between two rows that lie next to each other.
fn between(w: &Walk, a: &str, b: &str) -> f32 {
    song_row(w, b).top() - song_row(w, a).bottom()
}
/// Gaps of a mixed playlist open wide where a song fits, stay narrow where it clashes, and are heard.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn gaps_draw_songs_that_fit() {
    for (skin, tag) in skins() {
        let (mut w, _) = kitchen(skin, WIDE, false).await;
        let shot = |s: &str| format!("e7-magnet-{tag}-{s}");
        // An order of songs where each fits to the next, so that there are such gaps at all.
        w.app.0.open_arrange(&mut w.host.ctx, list("m_kitchen").uri(), "Kitchen radio");
        w.wait().await;
        w.click("Save order");
        w.wait().await;
        w.click("Mix");
        w.wait().await;
        w.scroll_to("Engines Below", 170.).await;
        let songs = titled(&mut w, "m_kitchen");
        let names = titles(&mut w, "m_kitchen");
        // A song, and two gaps in reach of it: one it fits into and one it does not.
        let gap = |w: &mut Walk, s: usize, slot: usize| [goes(w, &songs[slot - 1], &songs[s]), goes(w, &songs[s], &songs[slot])];
        let mut found = None;
        for s in 0..9 {
            let free: Vec<usize> = (1..9).filter(|n| *n != s && *n != s + 1).collect();
            let good = free.iter().copied().find(|n| gap(&mut w, s, *n).iter().all(|f| f.good()));
            let bad = free.iter().copied().find(|n| gap(&mut w, s, *n).iter().any(|f| !f.beats));
            if let (Some(good), Some(bad)) = (good, bad) {
                found = Some((s, good, bad));
                break;
            }
        }
        let (s, good, bad) = found.expect("gaps of both kinds");
        let from = w.top(&names[s]);
        let at = |w: &Walk, slot: usize| {
            let (a, b) = (song_row(w, &names[slot - 1]), song_row(w, &names[slot]));
            vec2(from.x + 330., (a.bottom() + b.top()) * 0.5 + 8.)
        };
        let (wide, narrow) = (at(&w, good), at(&w, bad));
        let rest = between(&w, &names[good - 1], &names[good]);
        carry(&mut w, from, narrow);
        w.frames(10);
        w.save(&shot("clash"));
        let closed = between(&w, &names[bad - 1], &names[bad]);
        let said = w.app.0.gap_says(&w.host.ctx).expect("a reason");
        assert!(said.0.ends_with("tempos clash") && !said.2, "{tag}: {said:?}");
        // To the one that fits. Its opening is a motion of its own.
        w.at(wide);
        let place = Rect::from_center_size(vec2(wide.x - 60., wide.y), vec2(420., 170.));
        assert!(w.strip(&shot("opens"), place, 24, 2) > 4, "{tag}");
        assert!(w.desk().local.mix_preview.is_none(), "{tag}: nothing is heard at once");
        w.frames(40);
        w.save(&shot("fits"));
        let open = between(&w, &names[good - 1], &names[good]);
        let said = w.app.0.gap_says(&w.host.ctx).expect("a reason");
        assert!(said.2, "{tag}: {said:?}");
        assert!(open - rest > 12. && closed - rest < 8. && open - closed > 10., "{tag}: {rest}, {closed} and {open}");
        // Held still it is heard, and that ends when the song is let go.
        for _ in 0..200 {
            w.frames(4);
            tokio::time::sleep(Duration::from_millis(10)).await;
            if w.desk().local.mix_preview.is_some() { break }
        }
        assert!(w.desk().local.mix_preview.is_some(), "{tag}: the transition is heard");
        w.save(&shot("heard"));
        let_go(&mut w);
        for _ in 0..100 {
            w.frames(2);
            tokio::time::sleep(Duration::from_millis(10)).await;
            if w.desk().local.mix_preview.is_none() { break }
        }
        assert!(w.desk().local.mix_preview.is_none(), "{tag}: and no longer than it is held");
        let after = titles(&mut w, "m_kitchen");
        assert_eq!(after[if s < good { good - 1 } else { good }], names[s], "{tag}: it is where it was let go");
        control(&mut w, 'z');
        w.frames(60);
        assert_eq!(titles(&mut w, "m_kitchen"), names, "{tag}");
        assert!((between(&w, &names[good - 1], &names[good]) - rest).abs() < 0.5, "{tag}: the rows are back");

        // Where nobody asked for tempos nothing is said.
        w.desk().toggle_mix(list("m_kitchen").uri());
        w.wait().await;
        let (from, to) = (w.top(&names[0]), song_row(&w, &names[4]).center());
        carry(&mut w, from, vec2(from.x + 330., to.y));
        assert!(w.app.0.gap_says(&w.host.ctx).is_none(), "{tag}");
        w.at(from);
        let_go(&mut w);
    }
    css::set_skin(Skin::Glass);
}
/// The songs that are recommended now, from the names of their buttons.
fn offered(w: &Walk) -> Vec<(i32, String)> {
    let mut all: Vec<(i32, String)> = w.host.ctx.access_nodes().iter().filter_map(|n| Some((n.rect.top() as i32, n.label.strip_prefix("Add ")?.to_owned()))).filter(|n| all_titles().contains(&n.1)).collect();
    all.sort();
    all
}
fn all_titles() -> HashSet<String> {
    fixture::all_tracks().into_iter().map(|t| t.title).collect()
}
/// Songs that fit are below a playlist: they are added there, taken back, and a refresh brings only others.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn songs_are_recommended_below_a_playlist() {
    for (skin, tag) in skins() {
        let (mut w, before) = kitchen(skin, NORMAL, false).await;
        let shot = |s: &str| format!("e7-suggest-{tag}-{s}");
        w.scroll_to("Recommended songs", 150.).await;
        w.wait().await;
        w.save(&shot("there"));
        let first = w.desk().v.suggest.shown();
        assert_eq!(first.len(), 10, "{tag}");
        assert!(first.iter().all(|t| !before.contains(t)), "{tag}: none is in the playlist");
        assert!(offered(&w).iter().map(|o| &o.1).eq(first.iter().take(offered(&w).len())), "{tag}: they are shown in their order");
        // The one that is added goes, the ones below it go up.
        let area = song_row(&w, &first[1]);
        w.click(&format!("Add {}", first[1]));
        let at = Rect::from_min_size(area.min, vec2(420., 5. * area.height()));
        assert!(w.strip(&shot("added"), at, 36, 3) > 5, "{tag}");
        w.wait().await;
        assert_eq!(titles(&mut w, "m_kitchen").last(), Some(&first[1]), "{tag}: it is the last song now");
        let second = w.desk().v.suggest.shown();
        assert!(!second.contains(&first[1]) && second[1] == first[2], "{tag}: {second:?}");
        // Two at once, while the first of them is still being saved.
        for t in [&second[0], &second[1]] {
            w.scroll_to("Recommended songs", 150.).await;
            w.click(&format!("Add {t}"));
        }
        w.wait().await;
        assert_eq!(titles(&mut w, "m_kitchen").len(), before.len() + 3, "{tag}");
        for _ in 0..3 {
            control(&mut w, 'z');
            w.wait().await;
        }
        assert_eq!(titles(&mut w, "m_kitchen"), before, "{tag}: all of it is taken back");
        // Others come, and none of them was there before.
        let mut seen: HashSet<String> = w.desk().v.suggest.shown().into_iter().collect();
        for turn in 0..2 {
            w.scroll_to("Recommended songs", 150.).await;
            w.click("Refresh");
            if turn == 0 {
                let at = Rect::from_min_size(area.min - vec2(0., area.height()), vec2(420., 6. * area.height()));
                assert!(w.strip(&shot("turns"), at, 36, 3) > 5, "{tag}");
            }
            w.wait().await;
            let now = w.desk().v.suggest.shown();
            assert!(!now.is_empty() && now.iter().all(|t| !seen.contains(t) && !before.contains(t)), "{tag}: {now:?} after {seen:?}");
            seen.extend(now)
        }
        w.save(&shot("others"));
        // At last there are no more, and it says so.
        for _ in 0..12 {
            w.scroll_to("Recommended songs", 150.).await;
            if w.desk().v.suggest.shown().is_empty() { break }
            w.click("Refresh");
            w.wait().await;
        }
        assert!(w.desk().v.suggest.shown().is_empty(), "{tag}");
        w.save(&shot("over"));
        // Whoever does not want them turns them off.
        w.click("Hide recommended songs");
        w.wait().await;
        assert!(w.node("Refresh").is_none() && w.desk().extra.no_suggestions, "{tag}");
        w.save(&shot("hidden"));
        w.adjust().await;
        w.scroll_to("Recommended songs below my playlists", 300.).await;
        w.save(&shot("setting"));
        w.click("Recommended songs below my playlists");
        assert!(!w.desk().extra.no_suggestions, "{tag}");

        // Nothing below the playlists of others, and a small window has room for a row.
        w.go(list("m_rain")).await;
        w.at(w.margin());
        for _ in 0..8 {
            w.events(&[E::Scroll(vec2(0., -600.))]);
            w.frames(20);
        }
        assert!(!w.host.ctx.access_nodes().iter().any(|n| n.label == "Recommended songs"), "{tag}");
        let (mut w, _) = kitchen(skin, SMALL, false).await;
        w.scroll_to("Recommended songs", 130.).await;
        w.wait().await;
        w.save(&shot("small"));
    }
    css::set_skin(Skin::Glass);
}
/// A note is written on a song of a playlist, read where it is, and stays with the song wherever it goes.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn songs_have_notes() {
    for (skin, tag) in skins() {
        let (mut w, names) = kitchen(skin, NORMAL, false).await;
        let shot = |s: &str| format!("e7-notes-{tag}-{s}");
        let words = "Mira played this on the way home from the lake, with the windows down and nobody talking.";
        let song = names[2].clone();
        let at = w.song_at(&song);
        w.right_press(at);
        w.frames(30);
        w.save(&shot("menu"));
        w.click("Add note");
        w.frames(30);
        // Nothing to save yet, and the letters go to the field at once.
        w.save(&shot("empty"));
        w.click("Save");
        w.frames(30);
        assert!(w.desk().extra.row_notes.is_empty() && w.desk().v.menu.is_some(), "{tag}: an empty one is no note");
        let field = w.top("Why is this song here?");
        w.press(field);
        w.text(words);
        w.frames(20);
        w.save(&shot("written"));
        w.click("Save");
        w.frames(60);
        assert!(w.desk().v.menu.is_none(), "{tag}");
        let mark = format!("Note: {words}");
        assert!(song_row(&w, &song).contains(w.top(&mark)), "{tag}: the mark is in the row");
        // The text is there for a pointer that rests on the mark.
        let on = w.top(&mark);
        w.at(on);
        w.frames(50);
        w.save(&shot("read"));
        let first = names[0].clone();
        // Wherever its row goes, the note goes with it.
        w.at(Vec2::ZERO);
        let (from, to) = (song_row(&w, &song), song_row(&w, &first));
        carry(&mut w, vec2(from.left() + 200., from.center().y), vec2(from.left() + 200., to.top() + 3.));
        let_go(&mut w);
        w.wait().await;
        assert_eq!(titles(&mut w, "m_kitchen")[0], song, "{tag}");
        assert!(song_row(&w, &song).contains(w.top(&mark)), "{tag}: it went with the song");
        // Taken out of the playlist and back.
        let at = w.song_at(&song);
        w.right_press(at);
        w.frames(20);
        w.click("Remove from playlist");
        w.wait().await;
        assert!(w.node(&mark).is_none(), "{tag}");
        control(&mut w, 'z');
        w.wait().await;
        assert!(song_row(&w, &song).contains(w.top(&mark)), "{tag}: it is back with the song");
        // A click opens it, and it can be another text. The keys do as well.
        w.click(&mark);
        w.frames(30);
        assert!(w.find("Edit note").is_some() || w.desk().v.menu.is_some(), "{tag}");
        w.save(&shot("edit"));
        control(&mut w, 'a');
        w.text("Short one");
        w.frames(4);
        w.key(Key::Enter, true, false);
        w.frames(40);
        assert!(w.node("Note: Short one").is_some() && w.desk().v.menu.is_none(), "{tag}");
        control(&mut w, 'z');
        w.frames(40);
        assert!(w.node(&mark).is_some(), "{tag}: the first text is back");
        // Deleted, and taken back.
        w.click(&mark);
        w.frames(30);
        w.click("Delete");
        w.frames(40);
        assert!(w.node(&mark).is_none() && w.desk().extra.row_notes.is_empty(), "{tag}");
        w.save(&shot("deleted"));
        let undo = undo_button(&w).expect("a way back");
        w.press(undo);
        w.frames(40);
        assert!(w.node(&mark).is_some(), "{tag}: the note is back");
        // It is still there when the program starts again.
        let kept = serde_json::to_string(&w.desk().extra).expect("it can be written");
        let read: Extras = serde_json::from_str(&kept).expect("it can be read");
        assert_eq!(read.row_notes, w.desk().extra.row_notes, "{tag}");

        // The list of another person has none.
        w.go(list("m_rain")).await;
        let theirs = titles(&mut w, "m_rain")[0].clone();
        let at = w.song_at(&theirs);
        w.right_press(at);
        w.frames(20);
        assert!(w.find("Add note").is_none(), "{tag}");
        w.tap(Key::Escape);

        // In a small window a long name makes room for the mark.
        let (mut w, names) = kitchen(skin, SMALL, false).await;
        let long = names.iter().max_by_key(|n| n.len()).expect("a song").clone();
        let row = w.desk().pages[&list("m_kitchen")].clone();
        let Page::List(l) = &*row else { panic!() };
        for (n, name) in names.iter().enumerate().filter(|(n, name)| **name == long || *n < 2) {
            w.app.0.write_note(&mut w.host.ctx, list("m_kitchen").uri(), &l.uids[n]);
            w.frames(20);
            if n == 0 {
                w.save(&shot("small-window"));
            }
            w.text(&format!("About {name}"));
            w.click("Save");
            w.frames(30);
        }
        w.scroll_to(&long, 200.).await;
        w.wait().await;
        let at = w.top(&format!("Note: About {long}"));
        w.at(at);
        w.frames(50);
        assert!(song_row(&w, &long).contains(at), "{tag}");
        w.save(&shot("small"));
    }
    css::set_skin(Skin::Glass);
}
/// What DJ picks becomes a playlist that knows what was asked for, and is filled anew on request.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_dj_set_becomes_a_playlist() {
    for (skin, tag) in skins() {
        let (mut w, _) = kitchen(skin, NORMAL, false).await;
        let shot = |s: &str| format!("e7-dj-{tag}-{s}");
        w.desk().open_dj();
        w.frames(60);
        assert!(w.node("Save as a playlist").is_none(), "{tag}: there is nothing to save yet");
        let field = w.find("Ask DJ for music…").expect("the field");
        w.press(field);
        w.text("late night synthwave, slow");
        w.frames(2);
        w.tap(Key::Enter);
        for _ in 0..100 {
            w.frames(2);
            tokio::time::sleep(Duration::from_millis(15)).await;
            if w.node("Save as a playlist").is_some() { break }
        }
        let at = w.desk().dj.bounds;
        assert!(w.strip(&shot("offer"), at, 40, 4) > 3, "{tag}");
        w.wait().await;
        w.save(&shot("offer-there"));
        w.click("Save as a playlist");
        w.frames(40);
        w.save(&shot("name"));
        w.press(w.host.ctx.access_nodes().iter().rev().find(|n| n.label == "Create").expect("the button").rect.center());
        w.frames(60);
        w.wait().await;
        w.frames(40);
        // It opens, and says what was asked for.
        assert_eq!(w.desk().route, list("saved"), "{tag}");
        let first = titles(&mut w, "saved");
        assert!(w.node("Refresh now").is_some() && serde_json::to_string(&w.desk().extra.prompts).unwrap().contains("late night synthwave, slow"), "{tag}");
        w.at(Vec2::ZERO);
        w.frames(200);
        w.save(&shot("page"));
        // Asked again: it says so while it waits, and the songs change before the eyes.
        w.click("Refresh now");
        w.frames(12);
        w.save(&shot("busy"));
        assert!(w.node("Refreshing…").is_some(), "{tag}");
        for _ in 0..200 {
            w.frames(1);
            tokio::time::sleep(Duration::from_millis(10)).await;
            if titles(&mut w, "saved") != first { break }
        }
        w.frames(6);
        w.save(&shot("turns"));
        w.wait().await;
        w.save(&shot("refreshed"));
        let second = titles(&mut w, "saved");
        assert!(second != first && !second.is_empty(), "{tag}");
        control(&mut w, 'z');
        w.wait().await;
        assert_eq!(titles(&mut w, "saved"), first, "{tag}: it is as it was");
        // With other words, by the keyboard. The fixture picks the first songs for them, which are there already.
        let field = w.top("Let DJ pick");
        w.press(field);
        control(&mut w, 'a');
        w.text("the same again");
        w.frames(2);
        w.tap(Key::Enter);
        w.frames(4);
        assert!(w.node("Refreshing…").is_some(), "{tag}");
        w.wait().await;
        w.wait().await;
        assert_eq!(titles(&mut w, "saved"), first, "{tag}");
        assert!(serde_json::to_string(&w.desk().extra.prompts).unwrap().contains("the same again"), "{tag}: the new words stay");
        // It can be an ordinary playlist, and one with a request again.
        w.click("Forget the request");
        w.frames(40);
        assert!(w.node("Refresh now").is_none(), "{tag}");
        w.save(&shot("forgotten"));
        control(&mut w, 'z');
        w.frames(40);
        assert!(w.node("Refresh now").is_some(), "{tag}");
        // The panel leads there from now on.
        w.go(list("m_rain")).await;
        w.desk().open_dj();
        w.frames(60);
        w.click("Open playlist");
        w.wait().await;
        assert_eq!(w.desk().route, list("saved"), "{tag}");
        // Without DJ there is nobody to ask, and no line that says otherwise.
        w.desk().set_dj_access(false);
        w.frames(4);
        assert!(w.node("Refresh now").is_none(), "{tag}");

        let (mut w, _) = kitchen(skin, SMALL, false).await;
        w.desk().extra.prompts = serde_json::from_str(r#"{"spotify:playlist:saved":{"text":"Late night synthwave","at":1798000000}}"#).unwrap();
        w.go(list("saved")).await;
        w.save(&shot("small"));
        assert!(w.node("Refresh now").is_some(), "{tag}");
    }
    css::set_skin(Skin::Glass);
}
