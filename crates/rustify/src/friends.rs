//! What the people a listener follows play, or have played last, on the panel next to the page.
use super::*;
use crate::menus::Menu;
use crate::motion::Move;
use rustify_core::friends::{Friend, FriendsCache, FriendsError};
use rustify_player::now_secs;

/// Seconds between two questions while the panel is open. Nobody is asked while it is closed or while
/// the window is not in front.
const EVERY: u64 = 30;
/// Seconds after which opening the panel again asks at once.
const FRESH: u64 = 15;
/// Seconds until the next try when Spotify does not offer it here.
const LATER: u64 = 1_800;
/// Height of a line, of the picture in it, and where the words begin.
const LINE: f32 = 70.;
const FACE: f32 = 42.;
const WORDS: f32 = 60.;

#[derive(Default)]
pub struct Friends {
    all: Option<Vec<Friend>>,
    trouble: Option<FriendsError>,
    asking: bool,
    /// Questions in a row that Spotify did not answer. Each one makes the next wait longer.
    failed: u32,
    /// Names and pictures from the answers before.
    cache: Arc<FriendsCache>,
    /// Whether the main window is in front.
    pub looked_at: bool,
    /// When the last question was asked and when the next one is, in seconds.
    asked: u64,
    next: u64,
    /// When the first answer came, for the way in.
    came: Option<f64>,
    /// When somebody began with another song, by their address.
    turned: HashMap<String, f64>,
    seats: glide::Seats,
}
impl Friends {
    /// The panel was opened.
    pub fn open(&mut self) {
        self.next = self.next.min(self.asked + FRESH);
        self.came = None
    }
    /// Takes somebody away who was just hidden or blocked. Spotify leaves them out from the next answer on.
    pub fn leave(&mut self, username: &str) {
        if let Some(all) = &mut self.all {
            all.retain(|f| f.username() != username)
        }
    }
    #[cfg(feature = "lab")]
    pub fn asked(&self) -> bool {
        self.asked > 0
    }
    fn due(&mut self, now: u64) -> bool {
        let due = !self.asking && self.looked_at && now >= self.next;
        if due {
            (self.asking, self.asked) = (true, now)
        }
        due
    }
    fn took(&mut self, found: Result<Vec<Friend>, FriendsError>, now: u64, at: f64) {
        self.asking = false;
        match found {
            Ok(all) => {
                for f in &all {
                    let before = self.all.iter().flatten().find(|b| b.uri == f.uri);
                    if before.is_some_and(|b| b.song.uri != f.song.uri) {
                        self.turned.insert(f.uri.clone(), at);
                    }
                }
                (self.all, self.trouble, self.failed, self.next) = (Some(all), None, 0, now + EVERY)
            }
            Err(trouble) => {
                // What was known before is still true, and says itself how old it is.
                let refused = trouble != FriendsError::Network;
                self.failed += 1;
                (self.trouble, self.next) = (Some(trouble), now + if refused { LATER } else { EVERY << self.failed.min(4) });
                if refused {
                    self.all = None
                }
            }
        }
    }
}

impl Jobs {
    pub fn friends(&self, cache: Arc<FriendsCache>) {
        let j = self.clone();
        tokio::spawn(async move {
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                return j.send(Event::Friends(lab::fixture::friends().ok_or(FriendsError::Unavailable)));
            }
            let found = tokio::time::timeout(Duration::from_secs(40), rustify_core::friends::load(&j.api, &cache)).await;
            j.send(Event::Friends(found.unwrap_or(Err(FriendsError::Network))))
        });
    }
}

impl Desk {
    pub fn took_friends(&mut self, ctx: &Context, found: Result<Vec<Friend>, FriendsError>) {
        self.v.friends.took(found, now_secs(), ctx.time)
    }
    /// Opens and closes the panel, from the line above the page.
    pub fn friends_button(&mut self, ui: &mut Ui, a: Rect) {
        if icon(ui, "friends", a, Icon::Friends, tr("Friend activity"), self.v.pane == Pane::Friends) {
            self.flip(Pane::Friends)
        }
    }
    /// The panel with the friends.
    pub fn friends(&mut self, ui: &mut Ui) {
        if self.v.pane == Pane::Friends && self.v.friends.due(now_secs()) {
            self.jobs.friends(self.v.friends.cache.clone())
        }
        let Some(all) = self.v.friends.all.take() else {
            match self.v.friends.trouble {
                None => ScrollArea::new().id("friends").fade(4., 14.).show(ui, |ui| skeleton(ui, 0., LINE)),
                Some(trouble) => {
                    let said = match trouble {
                        FriendsError::Network => tr("Spotify could not be reached."),
                        FriendsError::Unavailable | FriendsError::BadResponse => tr("Spotify does not show the activity of friends here."),
                    };
                    if state(ui, Icon::Friends, tr("No friend activity"), said, Some((tr("Try again"), Icon::Repeat))) && !self.v.friends.asking {
                        (self.v.friends.next, self.v.friends.trouble) = (0, None);
                        ui.ctx.request_repaint()
                    }
                }
            }
            return;
        };
        if all.is_empty() {
            state(ui, Icon::Friends, tr("No friend activity"), tr("People you follow show up here when they share what they play."), None);
        } else {
            ScrollArea::new().id("friends").fade(4., 14.).show(ui, |ui| {
                ui.spacing = 0.;
                self.friend_lines(ui, &all);
                ui.space(12.)
            });
        }
        self.v.friends.all = Some(all)
    }
    fn friend_lines(&mut self, ui: &mut Ui, all: &[Friend]) {
        let still = self.extra.reduce;
        let now = ui.ctx.time;
        let came = *self.v.friends.came.get_or_insert(now);
        let whole = row(ui, LINE * all.len() as f32);
        let seat = |f: &Friend| Id::new(("friend-seat", &f.uri));
        self.v.friends.seats.begin(ui.ctx, Id::new("friends"), glide::sign(all.iter().map(|f| &f.uri)), || all.iter().map(seat).collect());
        for (n, f) in all.iter().enumerate() {
            let at = vec2(0., n as f32 * LINE);
            let (off, shown) = self.v.friends.seats.seat(ui.ctx, seat(f), at, LINE, |n| vec2(0., n as f32 * LINE));
            // They come in one after the other, those out of view with the last.
            let t = if still { 1. } else { ((now - came) as f32 / motion::secs(Move::Panel, 0.32) as f32 - n.min(8) as f32 * 0.12).clamp(0., 1.) };
            if t < 1. {
                ui.ctx.request_repaint()
            }
            let ease = t * (2. - t);
            let b = sub(whole, 0., at.y, whole.width(), LINE).translate(off + vec2(0., 10. * (1. - ease)));
            if !b.intersects(&ui.clip) {
                continue;
            }
            let before = ui.opacity;
            ui.opacity *= shown * ease;
            self.friend_line(ui, b, f);
            ui.opacity = before
        }
    }
    /// Somebody with the song they played last. A press on the line plays it, and the names lead to their pages.
    fn friend_line(&mut self, ui: &mut Ui, b: Rect, f: &Friend) {
        // A song that could not be looked up has no name yet.
        let name = if f.song.name.is_empty() { tr("Unknown").to_owned() } else { f.song.name.clone() };
        let song = RecentItem {
            uri: f.song.uri.clone(),
            kind: EntityKind::Track,
            title: name.clone(),
            subtitle: f.artist.name.clone(),
            art: f.cover.clone(),
            artists: Some(&f.artist).filter(|a| a.uri.starts_with("spotify:artist:")).map(|a| ArtistRef { uri: a.uri.clone(), name: a.name.clone() }).into_iter().collect(),
            ..Default::default()
        };
        let spotify = css::spotify();
        let said = if f.playing { "Play {song}, which {name} listens to" } else { "Play {song}, last played by {name}" };
        let label = tf(said, &[("song", &name), ("name", &f.name)]);
        let (r, h) = hit(ui, ("friend", &f.uri), b, &label);
        let on = self.audio.now_playing.as_ref().is_some_and(|t| t.uri == f.song.uri);
        ui.painter().fill(b.shrink2(vec2(0., 2.)), if spotify { 4. } else { 12. }, Color::white(0.08 * h));

        let face = rect(b.left() + 8., b.center().y - FACE * 0.5, FACE, FACE);
        self.cover(ui, face, &f.picture, true, Icon::User);
        if h > 0.01 {
            let glyph = if on && self.audio.is_on() { Icon::Pause } else { Icon::Play };
            on_color(ui, |ui| {
                ui.painter().fill(face, FACE * 0.5, Color::black(0.55 * h));
                ui.painter().icon(face.center(), 19., glyph, WHITE.fade(h))
            })
        }

        let x = b.left() + WORDS;
        let w = b.right() - x - 8.;
        let ago = if f.playing { String::new() } else { format_added_at(&session::iso(f.at)) };
        let ago_w = if f.playing { 18. } else { ui.ctx.measure(&ago, 12., Weight::Regular).x.min(w * 0.5) };
        let line = |y: f32, w: f32| rect(x, b.top() + y, w, 18.);
        if f.playing {
            // Who listens right now has the bars in the place of the time.
            let before = ui.opacity;
            ui.opacity *= 1. - h;
            beat::bars_elsewhere(ui, vec2(x + w - 7., b.top() + 18.), 13., self.extra.beat == beat::Beat::Off || self.extra.reduce, accent_color());
            ui.opacity = before
        } else {
            right(ui, rect(x, b.top() + 9., w, 18.), &ago, 12., Weight::Regular, muted_color().fade(1. - h));
        }
        let more = Rect::from_center_size(vec2(b.right() - 20., b.top() + 18.), Vec2::splat(28.));
        ui.painter().icon(more.center(), 18., Icon::Ellipsis, muted_color().fade(h));

        let (open_name, menu_name) = link_text_ex(ui, ("friend-name", &f.uri), line(9., w - ago_w - 10.), &f.name, 14., Weight::Semibold, WHITE);
        // Another song comes up from below in the place of the last one.
        let turn = self.v.friends.turned.get(&f.uri).map_or(1., |at| ((ui.ctx.time - at) / motion::secs(Move::Panel, 0.4)) as f32);
        let turn = if turn >= 1. || self.extra.reduce {
            self.v.friends.turned.remove(&f.uri);
            1.
        } else {
            ui.ctx.request_repaint();
            turn * (2. - turn)
        };
        let before = ui.opacity;
        ui.opacity *= turn;
        let low = 8. * (1. - turn);
        let title_w = ui.ctx.measure(&name, 13., Weight::Medium).x.min(w);
        text(ui, line(27.5 + low, w), &name, 13., Weight::Medium, if on { accent_color() } else { text_color().fade(0.86) });
        let (mut open, mut menu) = (None, None);
        let by = w - title_w - 16.;
        if !f.artist.name.is_empty() && by > 24. {
            let dot = line(27.5 + low, w).translate(vec2(title_w, 0.));
            center(ui, Rect { max: vec2(dot.left() + 14., dot.bottom()), ..dot }, "·", 13., Weight::Regular, muted_color());
            let a = rect(dot.left() + 14., dot.top(), by, 18.);
            let (go, more) = link_text_ex(ui, ("friend-artist", &f.uri), a, &f.artist.name, 13., Weight::Regular, muted_color());
            open = go.then_some(&f.artist.uri);
            menu = more.then(|| song.artists.first().cloned().map(Menu::artist)).flatten()
        }
        if let Some(from) = &f.from {
            let icon = match from.uri.split(':').nth(1) {
                Some("album") => Icon::AlbumStack,
                Some("artist") => Icon::User,
                _ => Icon::Music,
            };
            ui.painter().icon(vec2(x + 6., b.top() + 54.5 + low), 12., icon, muted_color());
            let (go, _) = link_text_ex(ui, ("friend-from", &f.uri), line(45.5 + low, w - 17.).translate(vec2(17., 0.)), &from.name, 12., Weight::Regular, muted_color());
            open = open.or(go.then_some(&from.uri))
        }
        ui.opacity = before;

        let person = Menu::Profile { username: f.username().to_owned(), own: false };
        let of_song = self.played_menu(&song);
        self.v.right_targets.push((b, of_song.clone()));
        self.v.right_targets.push((line(9., w - ago_w - 10.), person.clone()));
        let dots = ui.ctx.input.pointer.is_some_and(|p| more.contains(p));
        if menu_name {
            self.know_person(f.username());
            self.popup(ui.ctx, person)
        } else if let Some(menu) = menu {
            self.popup(ui.ctx, menu)
        } else if r.secondary_clicked || r.clicked() && dots {
            self.popup(ui.ctx, of_song)
        } else if open_name {
            self.v.expanded = false;
            self.go(Route::User(f.uri.clone()))
        } else if let Some(uri) = open.cloned() {
            self.v.expanded = false;
            self.open(ui.ctx, &uri)
        } else if r.clicked() {
            self.play_played(ui.ctx, &song)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustify_core::friends::Named;

    fn played(who: &str, song: &str, at: u64) -> Friend {
        let named = |kind: &str, n: &str| Named { uri: format!("spotify:{kind}:{n}"), name: n.into() };
        Friend { uri: format!("spotify:user:{who}"), name: who.into(), at, song: named("track", song), ..Default::default() }
    }
    #[test]
    fn friends_are_asked_for_now_and_then() {
        let mut f = Friends::default();
        assert!(!f.due(1_000), "nobody looks at it");
        f.looked_at = true;
        assert!(f.due(1_000));
        assert!(!f.due(1_001), "one question at a time");
        f.took(Ok(vec![played("bo", "b", 2), played("ann", "a", 1)]), 1_002, 0.);
        assert!(!f.due(1_002 + EVERY - 1) && f.due(1_002 + EVERY));
        f.took(Err(FriendsError::Network), 1_050, 1.);
        assert!(f.all.is_some() && f.trouble == Some(FriendsError::Network), "what was known stays");
        assert!(!f.due(1_050 + 2 * EVERY - 1), "it waits longer after a failure");
        // Opened again it asks soon, but not each time.
        f.open();
        assert!(f.due(1_002 + EVERY + FRESH));
        f.took(Ok(Vec::new()), 1_100, 1.);
        f.open();
        assert!(!f.due(f.asked + FRESH - 1) && f.due(f.asked + FRESH));
        f.took(Err(FriendsError::Unavailable), 1_200, 1.);
        assert!(f.all.is_none() && !f.due(1_200 + LATER - 1));
    }
    #[test]
    fn only_another_song_turns_a_line() {
        let mut f = Friends::default();
        f.took(Ok(vec![played("ann", "a", 1), played("bo", "b", 2)]), 1, 5.);
        assert!(f.turned.is_empty(), "those that are new come in with the list");
        f.took(Ok(vec![played("ann", "c", 3), played("bo", "b", 2)]), 2, 6.);
        assert_eq!(f.turned.keys().collect::<Vec<_>>(), ["spotify:user:ann"]);
        f.leave("ann");
        assert_eq!(f.all.unwrap().len(), 1);
    }
}
