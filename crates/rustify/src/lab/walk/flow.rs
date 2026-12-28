//! Walks: how playing starts, stops and goes on.
use super::*;
use rustify_player::pretend;

/// Steps in real time until something has happened.
async fn until(w: &mut Walk, what: &str, done: impl Fn(&Desk) -> bool) {
    let start = Instant::now();
    while !done(w.desk_ref()) {
        assert!(start.elapsed().as_secs() < 12, "never: {what}");
        w.frames(1);
        tokio::time::sleep(Duration::from_millis(16)).await;
    }
}
/// The part of the window above the bar of the player, in which its cards are.
fn over_the_bar(w: &Walk) -> Rect {
    let (bar, s) = (w.desk_ref().v.player_bar, w.host.ctx.screen);
    Rect { min: vec2(s.right() - 430., bar.top() - 160.), max: s.max }
}

/// The headphones leave while a song plays: it stops, and goes on with them or somewhere else.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn headphones_leave_and_come_back() {
    for (skin, tag) in skins() {
        pretend::plug("Headphones", true);
        let mut w = Walk::new(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.go(list("m_road")).await;
        w.play("water", 1, 112_000, false).await;
        w.desk().player.set_volume(0.9);
        w.wait().await;
        assert!(w.desk().audio.is_playing(), "{tag}");
        let correction = rustify_player::Correction::parse("Preamp: -1 dB\nFilter 1: ON PK Fc 100 Hz Gain 1 dB Q 1").unwrap();
        w.desk().change_profile(|e| e.eq_headphones = Some(headphones::Headphones { name: "Studio".into(), correction, ..Default::default() }));
        let corrected = |w: &mut Walk| w.desk().player.equalizer().live().filters > 0;
        let shot = |n: &str| format!("unplugged-{tag}-{n}");

        pretend::unplug("Headphones");
        until(&mut w, "the music stops", |d| d.audio.gone.is_some()).await;
        let at = over_the_bar(&w);
        assert!(w.strip(&shot("comes"), at, 36, 1) > 5, "{tag}: the card just stands there");
        w.wait().await;
        let gone = w.desk().audio.gone.clone().unwrap();
        assert_eq!(gone.name, "Headphones");
        assert!(w.desk().audio.paused && !w.desk().audio.is_on(), "{tag}");
        w.at(Vec2::ZERO);
        w.wait().await;
        w.save(&shot("card"));
        assert!(w.node("Play here").is_some() && w.node("Always keep playing").is_some(), "{tag}");

        // The same headphones again: the music goes on by itself, a moment before the place.
        pretend::plug("Headphones", true);
        until(&mut w, "the music goes on", |d| d.audio.is_playing()).await;
        let back = w.desk().audio.position_ms;
        assert!((gone.position_ms - 1600..gone.position_ms).contains(&back), "{tag}: {back} after {}", gone.position_ms);
        let at = over_the_bar(&w);
        w.strip(&shot("goes"), at, 48, 2);
        w.wait().await;
        assert!(w.node("Play here").is_none(), "{tag}");
        assert_eq!(w.desk().audio.volume, 0.9, "{tag}");
        assert!(corrected(&mut w), "{tag}");

        // Gone again, and on the loudspeakers it is not as loud as on the head.
        pretend::unplug("Headphones");
        until(&mut w, "the music stops", |d| d.audio.gone.is_some()).await;
        w.wait().await;
        w.click("Play here");
        until(&mut w, "the music goes on", |d| d.audio.is_playing()).await;
        w.wait().await;
        assert!(w.desk().audio.volume <= 0.4, "{tag}: {}", w.desk().audio.volume);
        assert!(w.node("Play here").is_none(), "{tag}");
        assert!(!corrected(&mut w) && w.desk().extra.eq_headphones.is_none(), "{tag}: made for the head");

        // Lost with the wish to go on in any case.
        pretend::plug("Headphones", true);
        let mut w = Walk::new(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.play("water", 1, 112_000, false).await;
        w.desk().player.set_volume(0.9);
        w.wait().await;
        pretend::unplug("Headphones");
        until(&mut w, "the music stops", |d| d.audio.gone.is_some()).await;
        w.wait().await;
        w.click("Always keep playing");
        until(&mut w, "the music goes on", |d| d.audio.is_playing()).await;
        w.wait().await;
        w.save(&shot("always"));
        assert!(w.desk().extra.plays_on, "{tag}");
        assert!(w.desk().audio.volume <= 0.4, "{tag}");
        w.desk().player.set_volume(0.3);
        w.wait().await;
        pretend::plug("Headphones", true);
        until(&mut w, "the music goes on with them", |d| d.audio.is_playing() && d.audio.volume == 0.9).await;
        pretend::unplug("Headphones");
        until(&mut w, "the music goes on without them", |d| d.audio.is_playing() && d.audio.volume == 0.3).await;
        assert!(w.desk().audio.gone.is_none(), "{tag}");

        // The switch among the settings.
        w.go(Route::Settings).await;
        w.scroll_to("Pause when headphones disconnect", 300.).await;
        w.save(&shot("setting"));
        w.click("Pause when headphones disconnect");
        w.wait().await;
        assert!(!w.desk().extra.plays_on, "{tag}");
    }
    css::set_skin(Skin::Glass);
}

/// Once the card is sent away, or the timer has ended, nobody expects the music any more. The headphones are only there.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn headphones_that_come_back_wake_nobody() {
    for (skin, tag) in skins() {
        for timer in [false, true] {
            pretend::plug("Headphones", true);
            let mut w = Walk::new(NORMAL).await;
            w.app.0.set_skin(&mut w.host.ctx, skin);
            w.play("water", 1, 112_000, false).await;
            w.wait().await;
            pretend::unplug("Headphones");
            until(&mut w, "the music stops", |d| d.audio.gone.is_some()).await;
            w.wait().await;
            if timer {
                w.desk().v.sleep = Some(SleepTimer::Minutes { until: Instant::now(), minutes: 5 });
                w.wait().await;
                assert!(w.desk().v.sleep.is_none(), "{tag}")
            } else {
                let card = w.find("Play here").unwrap();
                let far = |n: &&Node| (n.rect.center() - card).length();
                let cross = w.host.ctx.access_nodes().iter().filter(|n| n.label == "Close").min_by(|a, b| far(a).total_cmp(&far(b))).expect("a cross").rect.center();
                w.press(cross);
                w.wait().await;
                assert!(w.node("Play here").is_none(), "{tag}")
            }
            pretend::plug("Headphones", true);
            tokio::time::sleep(Duration::from_millis(1_600)).await;
            w.wait().await;
            assert!(!w.desk().audio.is_on() && w.desk().audio.paused, "{tag}: it begins by itself");
            // By hand it does.
            w.desk().toggle();
            until(&mut w, "the music", |d| d.audio.is_playing()).await
        }
    }
    css::set_skin(Skin::Glass);
}

/// The same card in a small window, over the big player, over the visualizer and in a long language, and sent away by
/// hand.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn headphones_leave_a_small_window() {
    for (skin, tag) in skins() {
        for (size, name, device) in [(SMALL, "small", "Headphones"), (NORMAL, "stage", "Headphones"), (NORMAL, "picture", "Headphones"), (SMALL, "long", "Headphones of Mira (Hands-Free AG Audio)")] {
            pretend::plug(device, true);
            let mut w = Walk::new(size).await;
            w.app.0.set_skin(&mut w.host.ctx, skin);
            w.play("water", 1, 112_000, false).await;
            if name == "stage" {
                w.desk().expand_player();
                w.wait().await;
            }
            if name == "picture" {
                w.tap(Key::Char('v'));
                w.wait().await;
                w.frames(60);
                assert!(w.desk().v.visual.covers(), "{tag}")
            }
            pretend::unplug(device);
            until(&mut w, "the music stops", |d| d.audio.gone.is_some()).await;
            w.wait().await;
            w.save(&format!("unplugged-{tag}-{name}"));
            if name == "picture" {
                // It stays in sight while the visualizer goes, and lies on top of it.
                w.tap(Key::Char('v'));
                w.strip(&format!("unplugged-{tag}-over"), Rect { min: vec2(NORMAL.0 as f32 - 460., 0.), max: vec2(NORMAL.0 as f32, NORMAL.1 as f32) }, 40, 5);
                w.wait().await;
                w.save(&format!("unplugged-{tag}-picture-gone"));
                w.tap(Key::Char('v'));
                w.wait().await;
                w.frames(60);
                w.click("Play here");
                until(&mut w, "the music goes on", |d| d.audio.is_playing()).await;
                continue;
            }
            for label in ["Play here", "Always keep playing"] {
                let a = w.node(label).unwrap_or_else(|| panic!("{tag} {name}: no {label}")).rect;
                assert!(w.host.ctx.screen.contains(a.min) && w.host.ctx.screen.contains(a.max), "{tag} {name}: {label} at {a:?}");
            }
            // With the keyboard: the cross, then the two buttons.
            let id = w.node("Always keep playing").unwrap().id;
            w.host.ctx.set_focus(Some(id));
            w.key(Key::Tab, false, true);
            assert_eq!(w.on(), "Play here", "{tag} {name}");
            w.tap(Key::Enter);
            until(&mut w, "the music goes on", |d| d.audio.is_playing()).await;
        }
    }
    css::set_skin(Skin::Glass);
}

fn undo(w: &mut Walk) {
    w.key(Key::Char('z'), true, false);
    w.frames(2)
}
/// The songs that come, as they are told of.
fn coming(d: &Desk) -> Vec<String> {
    d.local.upcoming.iter().map(|u| u.track.uri.clone()).collect()
}
/// Plays the song `n` of a playlist over what is on, by a double click on its row.
async fn play_row(w: &mut Walk, name: &str, n: usize) {
    w.go(list(name)).await;
    let title = titles(w, name)[n].clone();
    let at = song_row(w, &title).center();
    w.press(at);
    w.press(at);
    let uri = format!("spotify:playlist:{name}");
    until(w, "the other list plays", |d| d.local.context_uri == uri && d.local.is_playing()).await;
}
/// Long enough for a queue to count as one that was listened to.
async fn a_while() {
    tokio::time::sleep(Duration::from_millis(4200)).await
}

/// A wrong double click takes the queue away. The message brings it back, and so do the key and the list.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_replaced_queue_comes_back() {
    for (skin, tag) in skins() {
        let (mut w, songs) = kitchen(skin, NORMAL, false).await;
        let shot = |n: &str| format!("past-{tag}-{n}");
        w.play("water", 1, 100_000, false).await;
        w.desk().v.pane = Pane::Queue;
        w.wait().await;
        w.desk().player.set_shuffle(true);
        let own = fixture::all_tracks().into_iter().find(|t| t.title == "Cabin 412").unwrap();
        w.desk().player.add_to_queue(own);
        w.wait().await;
        a_while().await;
        w.wait().await;
        let before = coming(w.desk_ref());
        assert!(before.len() > 3 && w.node("Earlier queues").is_none(), "{tag}");

        play_row(&mut w, "m_road", 2).await;
        let left = w.desk().local.past[0].position_ms;
        w.wait().await;
        w.save(&shot("message"));
        assert!(coming(w.desk_ref()) != before && w.node("Earlier queues").is_some(), "{tag}");
        a_while().await;
        w.click("Back: Playing something else now");
        let since = Instant::now();
        until(&mut w, "the album is back", |d| d.local.context_uri == "spotify:album:water").await;
        let s = w.host.ctx.screen;
        let at = if css::apple() { rect(s.right() - 420., 0., 420., 480.) } else { rect(s.right() - 760., 0., 760., 480.) };
        assert!(w.strip(&shot("comes"), at, 72, 2) > 6, "{tag}: it is just there");
        until(&mut w, "it plays", |d| d.local.is_playing()).await;
        assert_eq!(coming(w.desk_ref()), before, "{tag}: in the same order, with the own songs");
        let now = w.desk().local.position_ms;
        let most = left + 1500 + since.elapsed().as_millis() as u64;
        assert!(w.desk().local.shuffle && (left..most).contains(&now), "{tag}: {now} after {left}");
        w.wait().await;
        w.save(&shot("back"));

        // The key takes back what was done last, whatever that was.
        play_row(&mut w, "m_road", 1).await;
        w.go(list("m_kitchen")).await;
        let (uri, uid) = match w.desk().pages.get(&list("m_kitchen")).map(AsRef::as_ref) {
            Some(Page::List(l)) => (l.uri.clone(), l.uids[1].clone()),
            _ => panic!("no list"),
        };
        w.app.0.change(&mut w.host.ctx, changes::Change::Remove(uri, vec![uid]));
        until(&mut w, "the song is gone", |d| d.v.undos.len() == 1).await;
        w.wait().await;
        undo(&mut w);
        until(&mut w, "the song is there again", |d| d.v.undos.is_empty() && d.pending.is_none()).await;
        assert_eq!(titles(&mut w, "m_kitchen"), songs, "{tag}");
        assert_eq!(w.desk().local.context_uri, "spotify:playlist:m_road", "{tag}");
        undo(&mut w);
        until(&mut w, "the album is back", |d| d.local.context_uri == "spotify:album:water" && d.local.is_playing()).await;
        assert_eq!(coming(w.desk_ref()), before, "{tag}");

        // Out of the list. That can be taken back too.
        w.wait().await;
        a_while().await;
        play_row(&mut w, "m_road", 0).await;
        w.wait().await;
        a_while().await;
        w.click("Earlier queues");
        w.frames(5);
        w.save(&shot("opens"));
        w.wait().await;
        w.save(&shot("list"));
        let album = w.host.ctx.access_nodes().iter().find(|n| n.label.starts_with("Long Way Down to Water, ")).expect("the album").rect.center();
        w.press(album);
        until(&mut w, "the album is back", |d| d.local.context_uri == "spotify:album:water" && d.local.is_playing()).await;
        w.wait().await;
        assert_eq!(coming(w.desk_ref()), before, "{tag}");
        undo(&mut w);
        until(&mut w, "the playlist is back", |d| d.local.context_uri == "spotify:playlist:m_road" && d.local.is_playing()).await;

        // A long jump in the song.
        w.wait().await;
        w.desk().player.seek_ms(20_000);
        until(&mut w, "it is there", |d| (20_000..30_000).contains(&d.local.position_ms)).await;
        tokio::time::sleep(Duration::from_millis(1600)).await;
        w.desk().player.seek_ms(120_000);
        until(&mut w, "it is there", |d| d.local.position_ms >= 120_000).await;
        undo(&mut w);
        until(&mut w, "the place is back", |d| (20_000..30_000).contains(&d.local.position_ms)).await;
        assert_eq!(w.desk().local.context_uri, "spotify:playlist:m_road", "{tag}: only the jump");

        // The key is for edits first. Another song of the same list is nothing to take back, and no jump comes before
        // an edit that was just made.
        w.go(list("m_kitchen")).await;
        let (uri, uid) = match w.desk().pages.get(&list("m_kitchen")).map(AsRef::as_ref) {
            Some(Page::List(l)) => (l.uri.clone(), l.uids[2].clone()),
            _ => panic!("no list"),
        };
        w.app.0.change(&mut w.host.ctx, changes::Change::Remove(uri, vec![uid]));
        until(&mut w, "the song is gone", |d| d.v.undos.len() == 1).await;
        a_while().await;
        let before = w.desk().local.now_playing.clone();
        play_row(&mut w, "m_road", 3).await;
        until(&mut w, "another song plays", |d| d.local.is_playing() && d.local.now_playing.as_ref().map(|t| &t.uri) != before.as_ref().map(|t| &t.uri)).await;
        tokio::time::sleep(Duration::from_millis(1600)).await;
        w.desk().player.seek_ms(120_000);
        until(&mut w, "it is there", |d| d.local.position_ms >= 120_000).await;
        w.frames(4);
        undo(&mut w);
        until(&mut w, "the edit is taken back", |d| d.v.undos.is_empty() && d.pending.is_none()).await;
        assert_eq!(titles(&mut w, "m_kitchen"), songs, "{tag}");
        assert!(w.desk().local.position_ms >= 120_000, "{tag}: the song goes on");
        // Now the jump is the last thing.
        undo(&mut w);
        until(&mut w, "the place is back", |d| d.local.position_ms < 60_000).await
    }
    css::set_skin(Skin::Glass);
}

/// The same in a small window whose queue is closed, where the last song was the only one and nothing comes after it.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_replaced_queue_comes_back_in_a_small_window() {
    for (skin, tag) in skins() {
        let mut w = Walk::new(SMALL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.desk().player.set_autoplay(false);
        w.play("water", 1, 100_000, false).await;
        a_while().await;
        let song = fixture::all_tracks().into_iter().find(|t| t.title == "Cabin 412").unwrap();
        w.desk().single(&song);
        until(&mut w, "the song plays", |d| d.local.context_len == 1 && d.local.is_playing()).await;
        w.wait().await;
        w.save(&format!("past-{tag}-small"));
        w.desk().v.pane = Pane::Queue;
        w.wait().await;
        w.save(&format!("past-{tag}-small-empty"));
        // With the keyboard.
        let id = w.node("Earlier queues").expect("a button").id;
        w.host.ctx.set_focus(Some(id));
        w.tap(Key::Enter);
        w.wait().await;
        w.save(&format!("past-{tag}-small-list"));
        w.tap(Key::Escape);
        w.wait().await;
        w.desk().v.pane = Pane::None;
        w.wait().await;
        undo(&mut w);
        until(&mut w, "the album is back", |d| d.local.context_uri == "spotify:album:water").await;
        let at = w.host.ctx.screen;
        w.strip(&format!("past-{tag}-small-comes"), at, 60, 6);
        until(&mut w, "it plays", |d| d.local.is_playing()).await;
    }
    css::set_skin(Skin::Glass);
}

/// Where the lyrics or the player are in the pictures.
fn lyrics_open(w: &mut Walk, skin: Skin) {
    w.desk().v.pane = if skin == Skin::Spotify { Pane::Lyrics } else { Pane::None };
    w.desk().v.expanded = skin != Skin::Spotify;
    w.desk().v.stage.mode = 1
}
/// Pauses at `ms`, waits for `long` as if it were minutes, and presses the button again.
async fn pause_and_go_on(w: &mut Walk, ms: u64, long: bool) -> u64 {
    if w.desk().local.is_playing() {
        w.desk().player.send(PlayerCommand::SetPaused(true));
        until(w, "it is paused", |d| d.local.paused).await
    }
    // It was paused there, and not only looked for.
    w.desk().player.seek_ms(ms);
    w.desk().player.send(PlayerCommand::SetPaused(false));
    until(w, "it plays there", |d| d.local.is_playing() && d.local.position_ms.abs_diff(ms) < 600).await;
    w.desk().player.send(PlayerCommand::SetPaused(true));
    until(w, "it is paused", |d| d.local.paused).await;
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(1100) {
        w.frames(2);
        tokio::time::sleep(Duration::from_millis(15)).await
    }
    let at = w.desk().local.position_ms;
    if long {
        w.desk().player.send(PlayerCommand::RestLong)
    }
    w.tap(Key::Space);
    until(w, "it goes on", |d| d.local.is_playing()).await;
    at
}

/// After a long pause a song goes on from the start of its line or its bar, and after a short one where it was.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_song_goes_on_from_the_start_of_the_line() {
    for (skin, tag) in skins() {
        let mut w = Walk::new(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.play("water", 1, 1_000, false).await;
        lyrics_open(&mut w, skin);
        w.wait().await;
        // The fourth line begins at 25.2 seconds.
        let at = pause_and_go_on(&mut w, 28_400, true).await;
        let again = w.desk().local.again.unwrap_or_else(|| panic!("{tag}: not from the line"));
        assert_eq!((again.from_ms, again.until_ms / 1000), (25_200, at / 1000), "{tag}");
        let screen = w.host.ctx.screen;
        assert!(w.strip(&format!("line-{tag}-back"), screen, 48, 4) > 6, "{tag}: it is just there");
        w.save(&format!("line-{tag}-sung"));
        assert!((25_200..27_600).contains(&w.desk().local.position_ms), "{tag}");
        w.wait().await;
        let at = pause_and_go_on(&mut w, 28_400, false).await;
        assert!(w.desk().local.again.is_none() && w.desk().local.position_ms.abs_diff(at) < 700, "{tag}: that was short");
        // Held, the keys go by the lines.
        w.wait().await;
        w.desk().player.send(PlayerCommand::SetPaused(true));
        w.desk().player.seek_ms(21_000);
        until(&mut w, "it is there", |d| d.local.position_ms.abs_diff(21_000) < 60).await;
        let shift = Modifiers { shift: true, ..Default::default() };
        w.frames(150);
        w.events(&[E::Modifiers(shift), E::Key(Key::Right)]);
        until(&mut w, "five seconds", |d| d.local.position_ms.abs_diff(26_000) < 60).await;
        for line in [36_000, 41_400, 46_800] {
            w.frames(20);
            w.events(&[E::Repeat(Key::Right)]);
            until(&mut w, "the next line", |d| d.local.position_ms.abs_diff(line) < 60).await
        }
        for line in [41_400, 36_000] {
            w.frames(20);
            w.events(&[E::Repeat(Key::Left)]);
            until(&mut w, "the line before", |d| d.local.position_ms.abs_diff(line) < 60).await
        }
        w.events(&[E::Modifiers(Modifiers::default())]);
        // Who does not want that has it as before.
        w.desk().extra.goes_on_exactly = true;
        let at = pause_and_go_on(&mut w, 28_400, true).await;
        assert!(w.desk().local.again.is_none() && w.desk().local.position_ms.abs_diff(at) < 700, "{tag}: not wanted");
    }
    css::set_skin(Skin::Glass);
}

/// Without lyrics it is the bar, and the line of the player slides back. In a small window, with the switch for it.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_song_goes_on_from_the_start_of_the_bar() {
    for (skin, tag) in skins() {
        let mut w = Walk::new(SMALL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.play("water", 2, 1_000, false).await;
        let at = pause_and_go_on(&mut w, 60_900, true).await;
        let again = w.desk().local.again.unwrap_or_else(|| panic!("{tag}: not from the bar"));
        let uri = w.desk().local.now_playing.as_ref().unwrap().uri.clone();
        let bar = fixture::grid(&uri).beats.iter().filter(|b| b.1 && u64::from(b.0) <= at).last().unwrap().0;
        assert_eq!(again.from_ms, bar as u64, "{tag}: paused at {at}");
        let s = w.host.ctx.screen;
        w.strip(&format!("line-{tag}-small-back"), rect(0., s.bottom() - 130., s.width(), 130.), 48, 4);
        w.go(Route::Settings).await;
        w.desk().v.settings_query = "start of the line".into();
        w.wait().await;
        w.save(&format!("line-{tag}-small-setting"));
        w.click("Go on from the start of the line");
        assert!(w.desk().extra.goes_on_exactly, "{tag}");
    }
    css::set_skin(Skin::Glass);
}

/// The computer stays awake as long as the music plays, unless the listener does not want that.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn the_computer_stays_awake_while_music_plays() {
    use std::sync::atomic::Ordering::Relaxed;
    let held = |_: &Desk| awake::HELD.load(Relaxed);
    let free = |_: &Desk| !awake::HELD.load(Relaxed);
    for (skin, tag) in skins() {
        for (size, name) in [(NORMAL, ""), (SMALL, "-small")] {
            let mut w = Walk::new(size).await;
            w.app.0.set_skin(&mut w.host.ctx, skin);
            until(&mut w, "nothing plays", free).await;
            w.play("water", 1, 1_000, false).await;
            until(&mut w, "it is awake", held).await;
            w.tap(Key::Space);
            until(&mut w, "it may sleep", free).await;
            w.tap(Key::Space);
            until(&mut w, "it is awake again", held).await;
            // The next song does not let it go.
            w.desk().player.next();
            until(&mut w, "the next song", |d| d.local.is_playing() && d.local.context_index == 2).await;
            assert!(awake::HELD.load(Relaxed), "{tag}");
            w.go(Route::Settings).await;
            const LABEL: &str = "Keep the computer awake while music plays";
            w.desk().v.settings_query = "awake".into();
            w.wait().await;
            w.save(&format!("awake-{tag}{name}-found"));
            w.click(LABEL);
            until(&mut w, "it may sleep though it plays", free).await;
            assert!(w.desk().extra.may_sleep && w.desk().local.is_playing(), "{tag}");
            w.desk().v.settings_query.clear();
            w.wait().await;
            // With the keyboard, where it stands among the others.
            let id = w.host.ctx.access_nodes().iter().find(|n| n.label == LABEL).expect("a switch").id;
            w.host.ctx.set_focus(Some(id));
            w.wait().await;
            w.save(&format!("awake-{tag}{name}-setting"));
            w.tap(Key::Enter);
            until(&mut w, "it is awake at once", held).await;
            // A settings file may say otherwise.
            let file = std::env::temp_dir().join(format!("rustify-awake-{}.json", std::process::id()));
            std::fs::write(&file, r#"{"rustify": 1, "settings": {"may_sleep": true}}"#).unwrap();
            let found = backup::Found::read(&file).unwrap_or_else(|e| panic!("{e}"));
            let _ = std::fs::remove_file(&file);
            w.desk().load_backup(found);
            until(&mut w, "it may sleep as the file says", free).await
        }
        until_dropped().await
    }
    css::set_skin(Skin::Glass);
}
/// A window that is gone keeps nothing awake.
async fn until_dropped() {
    let start = Instant::now();
    while awake::HELD.load(std::sync::atomic::Ordering::Relaxed) {
        assert!(start.elapsed() < Duration::from_secs(5), "it is still awake");
        tokio::time::sleep(Duration::from_millis(20)).await
    }
}

/// Plays on until the player can wait for a bar, which is not too near, and nobody skips a second time.
async fn ready_to_join(w: &mut Walk) {
    tokio::time::sleep(Duration::from_millis(1_600)).await;
    w.frames(1);
    until(w, "a bar", |d| {
        let grid = d.local.now_playing.as_ref().and_then(|t| d.mixer.grids.get(&t.uri)?.clone());
        let near = |b: &(u32, bool)| b.1 && (780..930).contains(&(b.0 as i64 - d.local.position_ms as i64));
        d.local.is_playing() && !d.local.mixing && d.may_wait() && grid.is_some_and(|g| g.beats.iter().any(near))
    })
    .await
}
/// Like `Walk::strip`, for as long as this takes in the real time of the player.
async fn live_strip(w: &mut Walk, name: &str, at: Rect, ms: u64) -> usize {
    let (start, frame) = (Instant::now(), Duration::from_millis(16));
    let (mut all, mut shown) = (Vec::new(), Duration::ZERO);
    while shown < Duration::from_millis(ms) {
        if shown < start.elapsed() {
            w.frames(1);
            shown += frame;
            if shown.as_millis() / 48 > all.len() as u128 {
                all.push(w.part(at))
            }
        }
        tokio::time::sleep(frame.saturating_sub(start.elapsed().saturating_sub(shown)) / 4).await
    }
    w.save_strip(name, &all)
}
fn joins(d: &Desk) -> bool {
    d.audio.joining.is_some()
}

/// Next waits for the bar with a ring around it, and a second press does not.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn the_next_song_comes_in_on_the_beat() {
    for (skin, tag) in skins() {
        for (size, name) in [(NORMAL, ""), (SMALL, "-small")] {
            let mut w = Walk::new(size).await;
            w.app.0.set_skin(&mut w.host.ctx, skin);
            w.go(list("m_road")).await;
            w.play("water", 1, 30_000, false).await;
            w.at(Vec2::ZERO);
            w.wait().await;
            let shot = |n: &str| format!("beat-{tag}{name}-{n}");
            // The covers first.
            let cover = w.desk().v.player_art.expand(14.);
            ready_to_join(&mut w).await;
            let old = w.desk().audio.now_playing.clone().unwrap();
            w.desk().skip(1);
            until(&mut w, "it waits", joins).await;
            let j = w.desk().audio.joining.clone().unwrap();
            assert!(j.until - j.since <= Duration::from_millis(1_160), "{tag}: {:?}", j.until - j.since);
            assert_eq!(w.desk().audio.now_playing.as_ref().unwrap().uri, old.uri, "{tag}: the old one plays on");
            assert_eq!(w.desk().audio.upcoming[0].track.uri, j.track.uri, "{tag}");
            assert!(live_strip(&mut w, &shot("covers"), cover, 1_700).await > 4, "{tag}: the cover just jumps");
            until(&mut w, "it is there", |d| d.audio.context_index == 2 && !joins(d)).await;
            assert_eq!(w.desk().audio.now_playing.as_ref().unwrap().uri, j.track.uri, "{tag}");
            w.frames(60);

            // The ring, with a press on the button.
            let ring = w.node("Next").expect("a button").rect.expand(12.);
            ready_to_join(&mut w).await;
            w.click("Next");
            until(&mut w, "it waits", joins).await;
            w.at(Vec2::ZERO);
            assert!(live_strip(&mut w, &shot("ring"), ring, 1_700).await > 8, "{tag}: no ring");
            until(&mut w, "it is there", |d| d.audio.context_index == 3).await;
            w.frames(60);

            // A second press skips at once.
            ready_to_join(&mut w).await;
            w.desk().skip(1);
            until(&mut w, "it waits", joins).await;
            w.save(&shot("waits"));
            tokio::time::sleep(Duration::from_millis(350)).await;
            w.desk().skip(1);
            until(&mut w, "the second press", |d| !joins(d) && d.audio.context_index == 4).await;

            // Previous calls it off.
            ready_to_join(&mut w).await;
            let song = w.desk().audio.now_playing.clone().unwrap();
            w.desk().skip(1);
            until(&mut w, "it waits", joins).await;
            w.desk().skip(-1);
            until(&mut w, "it is called off", |d| !joins(d)).await;
            live_strip(&mut w, &shot("off"), if name.is_empty() { cover } else { ring }, 1_150).await;
            w.wait().await;
            assert_eq!(w.desk().audio.now_playing.as_ref().unwrap().uri, song.uri, "{tag}");

            // In a pause there is no beat to wait for.
            ready_to_join(&mut w).await;
            w.tap(Key::Space);
            until(&mut w, "a pause", |d| d.audio.paused).await;
            w.desk().skip(1);
            until(&mut w, "it is there", |d| d.audio.context_index == 5).await;
            assert!(!joins(w.desk()), "{tag}");
        }
    }
    css::set_skin(Skin::Glass);
}

/// A double click and a song that is dropped on the player come in at the next bar too, and only if the listener
/// wants that.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_song_that_is_picked_comes_in_on_the_beat() {
    for (skin, tag) in skins() {
        let (mut w, songs) = kitchen(skin, NORMAL, false).await;
        w.play("water", 1, 30_000, false).await;
        let shot = |n: &str| format!("beat-{tag}-{n}");
        let start = w.desk().audio.now_playing.clone().unwrap().title;
        let mut others = songs.into_iter().filter(|s| *s != start).take(6);
        // On a busy computer the bar can be there before the second press.
        let (playing, picked) = loop {
            ready_to_join(&mut w).await;
            let playing = w.desk().audio.now_playing.clone().unwrap().title;
            let title = others.next().expect("never: it waits");
            // Between its name and the link to its record.
            let row = song_row(&w, &title);
            let at = vec2(row.left() + row.width() * 0.4, row.center().y);
            w.press(at);
            w.press(at);
            until(&mut w, "it is asked for", |d| joins(d) || d.audio.now_playing.as_ref().is_some_and(|t| t.title == title)).await;
            if joins(w.desk()) {
                break (playing, title);
            }
        };
        assert_eq!(w.desk().audio.now_playing.as_ref().unwrap().title, playing, "{tag}: the old one plays on");
        assert!(w.desk().audio.is_playing(), "{tag}");
        w.save(&shot("double-click"));
        until(&mut w, "the song of the row", |d| d.audio.now_playing.as_ref().is_some_and(|t| t.title == picked) && d.audio.is_playing()).await;

        let title = others.next().unwrap();
        let from = w.top(&title);
        let bar = w.desk().v.player_bar;
        carry(&mut w, from, bar.center());
        ready_to_join(&mut w).await;
        w.events(&[E::PointerUp]);
        until(&mut w, "it waits", joins).await;
        w.save(&shot("dropped"));
        until(&mut w, "the song that was dropped", |d| d.audio.now_playing.as_ref().is_some_and(|t| t.title == title) && d.audio.is_playing()).await;

        // The whole window, where the background goes along.
        ready_to_join(&mut w).await;
        w.desk().v.expanded = true;
        w.frames(90);
        w.wait().await;
        w.desk().skip(1);
        until(&mut w, "it waits", joins).await;
        let s = w.host.ctx.screen;
        live_strip(&mut w, &shot("large"), s, 1_700).await;
        until(&mut w, "it is there", |d| !joins(d)).await;
        w.desk().v.expanded = false;
        w.frames(90);

        w.go(Route::Settings).await;
        w.desk().v.settings_query = "on the beat".into();
        w.wait().await;
        w.save(&shot("setting"));
        w.click("Change songs on the beat");
        assert!(w.desk().extra.skips_at_once, "{tag}");
        until(&mut w, "no beats", |d| !d.may_wait()).await;
        // With the keyboard, where it stands among the others.
        w.desk().v.settings_query.clear();
        w.wait().await;
        let id = w.host.ctx.access_nodes().iter().find(|n| n.label == "Change songs on the beat").expect("a switch").id;
        w.host.ctx.set_focus(Some(id));
        w.wait().await;
        w.save(&shot("setting-off"));
        tokio::time::sleep(Duration::from_millis(1_600)).await;
        let index = w.desk().audio.context_index;
        w.desk().skip(1);
        let start = Instant::now();
        until(&mut w, "it changes as before", |d| d.audio.context_index != index).await;
        assert!(start.elapsed() < Duration::from_millis(900), "{tag}: {:?}", start.elapsed());
        w.tap(Key::Enter);
        assert!(!w.desk().extra.skips_at_once, "{tag}: with the keyboard");
    }
    css::set_skin(Skin::Glass);
}
