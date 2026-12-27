//! Songs that are slipped in between those of what plays. Smart Shuffle brings some that fit the whole playlist. The
//! list itself stays as it is, a small star marks each guest, and one press throws it out again.
//!
//! The player only keeps their places. Where one is missing and which song it is, is found out here.
use super::*;
use rust_glass::geometry::lerp;
use rust_glass::widgets::popup::tooltip;
use rustify_player::{Guest, UpcomingItem, UpcomingSource};

/// So many songs of the list are played between two guests.
const EVERY: usize = 3;
/// How many songs are asked for at once, and how few of them are left when more are asked for.
const ASKED: usize = 40;
const FEW: usize = 6;
/// More than that are not planned ahead.
const AHEAD: usize = 16;
/// Songs that are offered for one place. The first that may come takes it.
const OFFERS: usize = 3;
/// Seconds until somebody who had nothing is asked again.
const AGAIN: f64 = 180.;
/// Room the star takes before the name of an artist.
pub const STAR: f32 = 18.;

pub enum News {
    /// Songs that fit the list with that address.
    Fit(String, Vec<Track>),
}

/// Songs that can come, the best ones first.
#[derive(Default)]
struct Pool {
    list: String,
    songs: Vec<Track>,
    /// Since when somebody looks for more, and when the last answer had nothing new.
    asks: bool,
    dry: Option<f64>,
}
/// A guest that was thrown out, for as long as that can be taken back.
struct Thrown {
    number: u64,
    uri: String,
    /// The song it would have come behind.
    host: String,
}
#[derive(Default)]
pub struct State {
    /// Songs come at the moment.
    on: bool,
    revision: u64,
    pool: Pool,
    /// Those that came or were thrown out. They do not come again before the program is started anew.
    used: HashSet<String>,
    /// Songs of the list that stay without a guest, because theirs was thrown out.
    bare: HashSet<String>,
    /// The queue the last plan was made for, and how many songs there were to choose from.
    planned: (usize, usize),
    thrown: Option<Thrown>,
    /// The next row that is drawn is one of a guest.
    pub row: bool,
    /// The rows of guests in the queue, and the frame they are from.
    rows: (u64, Vec<(Rect, Id, String)>),
}

/// The songs behind which a guest is missing. `since` songs of the list were played since the last one, with the
/// one that plays.
fn places<'a>(playing: Option<&'a Track>, coming: &'a [UpcomingItem], since: usize, every: usize, bare: &HashSet<String>) -> Vec<&'a Track> {
    let mut count = since;
    let mut host = playing;
    let mut places = Vec::new();
    for item in coming {
        match item.source {
            UpcomingSource::UserQueue(_) => (),
            UpcomingSource::Guest(_) => (count, host) = (0, None),
            UpcomingSource::Context(_) => {
                // Behind the last song of the list there is none.
                if let Some(t) = host.filter(|_| count >= every) {
                    if !bare.contains(&t.uri) {
                        places.push(t)
                    }
                    count = 0
                }
                count += 1;
                host = Some(&item.track)
            }
            UpcomingSource::After(_) | UpcomingSource::Autoplay(_) => break,
        }
    }
    places
}

impl Jobs {
    /// Looks for songs that fit a list. `last` is one of its songs.
    fn find_guests(&self, list: String, last: Option<String>, skip: Vec<String>) {
        let j = self.clone();
        tokio::spawn(async move {
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                tokio::time::sleep(lab::fixture::LATENCY).await;
                return j.send(Event::Wander(News::Fit(list, lab::fixture::suggested(&skip))));
            }
            let sp = SpClient::new(j.api.clone());
            let work = rustify_core::suggest::songs_for(&sp, &j.api, &list, last.as_deref(), &skip, ASKED);
            let songs = tokio::time::timeout(Duration::from_secs(30), work).await.unwrap_or_default();
            j.send(Event::Wander(News::Fit(list, songs)))
        });
    }
}

impl Desk {
    /// Whether songs can be slipped into what plays here. DJ and lists that are mixed have an order of their own.
    fn takes_guests(&self) -> bool {
        let a = &self.local;
        self.remote_target().is_none() && a.context_len > 1 && a.context_uri != rustify_core::dj::URI && !a.context_uri.starts_with("spotify:show:") && !self.mixes(&a.context_uri)
    }
    /// Whether Smart Shuffle has something to go by.
    fn smart_fits(&self) -> bool {
        let uri = &self.local.context_uri;
        (uri.starts_with("spotify:playlist:") || matches!(uri.as_str(), LIKED | LIKED_SONGS_URI)) && self.takes_guests()
    }
    /// Whether the button for shuffle stands for more than that now.
    pub fn smart_shuffled(&self) -> bool {
        self.audio.shuffle && self.local.smart && self.smart_fits()
    }
    /// What that button is called.
    pub fn shuffle_name(&self) -> &'static str {
        if self.smart_shuffled() { tr("Smart Shuffle") } else { tr("Shuffle") }
    }
    /// Goes on to the next kind of shuffle, as the button and its key do. Returns whether there was one.
    pub fn smarter_shuffle(&mut self) -> bool {
        let next = self.extra.smart_shuffle && self.audio.shuffle && !self.local.smart && self.smart_fits();
        if next {
            self.player.send(PlayerCommand::Guests(Guest::Smart(true)))
        }
        next
    }
    /// The setting for that, below the one for the order.
    pub fn smart_shuffle_setting(&mut self, ui: &mut Ui) {
        if self.setting_switch(ui, tr("Smart Shuffle in the shuffle button"), self.extra.smart_shuffle) {
            self.extra.smart_shuffle ^= true;
            if !self.extra.smart_shuffle && self.local.smart {
                self.player.send(PlayerCommand::Guests(Guest::Smart(false)))
            }
            self.save()
        }
        library::setting_note(ui, tr("In playlists, another press slips in songs that fit. The playlist stays as it is."), !self.v.settings_query.trim().is_empty())
    }

    /// Keeps guests coming, as long as somebody wants them.
    pub fn wander_tick(&mut self, ctx: &mut Context) {
        let a = self.local.clone();
        if a.context_revision != self.v.wander.revision {
            self.v.wander.revision = a.context_revision;
            self.v.wander.bare.clear();
            self.forget_thrown(ctx)
        }
        let on = a.smart && a.shuffle && self.smart_fits();
        if on != self.v.wander.on {
            self.v.wander.on = on;
            self.v.wander.planned = Default::default();
            if !on {
                self.forget_thrown(ctx);
                self.player.send(PlayerCommand::Guests(Guest::Leave))
            }
        }
        if !on || a.now_playing.is_none() {
            return;
        }
        let mut s = std::mem::take(&mut self.v.wander);
        self.plan(ctx.time, &a, &mut s);
        self.v.wander = s
    }
    fn plan(&mut self, now: f64, a: &rustify_player::PlayerState, s: &mut State) {
        if s.pool.list != a.context_uri {
            s.pool = Pool { list: a.context_uri.clone(), ..Default::default() }
        }
        let sign = (Arc::as_ptr(&a.upcoming) as usize, s.pool.songs.len() + s.pool.asks as usize);
        let waits = s.pool.dry.is_some_and(|at| now - at < AGAIN);
        if s.planned == sign && (s.pool.asks || waits || !s.pool.songs.is_empty()) {
            return;
        }
        s.planned = sign;
        let guests = a.upcoming.iter().filter(|u| matches!(u.source, UpcomingSource::Guest(_))).map(|u| &u.track);
        s.used.extend(guests.chain(a.now_playing.iter().filter(|_| a.guests.plays)).map(|t| t.uri.clone()));
        let coming: HashSet<&str> = a.upcoming.iter().map(|u| u.track.uri.as_str()).collect();
        s.pool.songs.retain(|t| !s.used.contains(&t.uri) && !coming.contains(t.uri.as_str()));
        // A song that somebody put in the queue is not one of the list.
        let playing = a.now_playing.as_ref().filter(|t| !a.guests.plays && t.uri == a.context_song);
        let mut places = places(playing, &a.upcoming, a.guests.since, EVERY, &s.bare);
        places.truncate(AHEAD);
        if places.is_empty() {
            return;
        }
        let mut songs = s.pool.songs.iter().filter(|t| !self.track_blocked(t) && !self.is_ai_song(t) && !self.heard_lately(t));
        let come: Vec<(String, Track)> = places.iter().flat_map(|host| songs.by_ref().take(OFFERS).map(|t| (host.uri.clone(), t.clone())).collect::<Vec<_>>()).collect();
        let left = songs.count();
        if !come.is_empty() {
            self.player.send(PlayerCommand::Guests(Guest::Come { revision: a.context_revision, songs: come }))
        }
        if left < FEW && !s.pool.asks && !waits {
            (s.pool.asks, s.pool.dry) = (true, None);
            let last = places[0].uri.clone();
            let page = self.pages.get(&Route::item(&a.context_uri)).and_then(|p| p.playback().map(|p| p.2.iter().map(|t| t.uri.clone()).collect::<Vec<_>>())).unwrap_or_default();
            let skip = page.into_iter().chain(s.used.iter().cloned()).chain(s.pool.songs.iter().map(|t| t.uri.clone())).chain(coming.iter().map(|u| u.to_string())).collect();
            self.jobs.find_guests(a.context_uri.clone(), Some(last).filter(|u| u.starts_with("spotify:track:")), skip);
            s.planned.1 = s.pool.songs.len() + 1
        }
    }
    pub fn wander_news(&mut self, ctx: &mut Context, news: News) {
        let News::Fit(list, songs) = news;
        let s = &mut self.v.wander;
        if s.pool.list != list {
            return;
        }
        s.pool.asks = false;
        let new: Vec<Track> = songs.into_iter().filter(|t| !s.used.contains(&t.uri) && !s.pool.songs.iter().any(|p| p.uri == t.uri)).collect();
        if new.is_empty() {
            s.pool.dry = Some(ctx.time);
            let nobody = s.pool.songs.is_empty() && !self.local.upcoming.iter().any(|u| matches!(u.source, UpcomingSource::Guest(_)));
            if s.on && nobody {
                ctx.toast(Some(Icon::Info), tr("No songs were found that fit this playlist."))
            }
        }
        s.pool.songs.extend(new);
        s.planned = Default::default();
        ctx.request_repaint()
    }

    /// Whether this song is a guest that plays or comes.
    pub fn is_guest(&self, uri: &str) -> bool {
        let a = &self.local;
        self.remote_target().is_none()
            && (a.guests.plays && a.now_playing.as_ref().is_some_and(|t| t.uri == uri) || a.upcoming.iter().any(|u| matches!(u.source, UpcomingSource::Guest(_)) && u.track.uri == uri))
    }
    /// Takes a guest away. If it plays, the next song begins.
    pub fn throw_out(&mut self, ctx: &mut Context, uri: &str) {
        if !self.is_guest(uri) {
            return;
        }
        self.forget_thrown(ctx);
        let a = self.local.clone();
        let plays = a.guests.plays && a.now_playing.as_ref().is_some_and(|t| t.uri == uri);
        self.player.send(PlayerCommand::Guests(Guest::ThrowOut(uri.into())));
        let mut host = a.now_playing.as_ref().map(|t| t.uri.clone()).unwrap_or_default();
        if plays {
            self.skip(1)
        } else {
            let before = a.upcoming.iter().take_while(|u| u.track.uri != uri).filter(|u| matches!(u.source, UpcomingSource::Context(_)));
            if let Some(u) = before.last() {
                host.clone_from(&u.track.uri)
            }
            self.v.wander.bare.insert(host.clone());
        }
        let number = self.v.undo_number;
        self.v.undo_number += 1;
        self.v.wander.used.insert(uri.into());
        self.v.wander.thrown = Some(Thrown { number, uri: uri.into(), host });
        ctx.toast_action(Some(Icon::Sparkles), tr("Song thrown out"), tr("Undo"), number)
    }
    fn forget_thrown(&mut self, ctx: &mut Context) {
        if let Some(t) = self.v.wander.thrown.take() {
            ctx.close_toast(t.number)
        }
    }
    /// The number of a guest that can still come back.
    pub fn guest_deed(&self) -> Option<u64> {
        self.v.wander.thrown.as_ref().filter(|_| self.remote_target().is_none()).map(|t| t.number)
    }
    pub fn undo_guest(&mut self, ctx: &mut Context, number: Option<u64>) -> bool {
        let last = self.pending.is_none() && self.last_deed().is_some() && self.last_deed() == self.guest_deed();
        let Some(t) = self.v.wander.thrown.take_if(|t| number.map_or(last, |n| n == t.number)) else { return false };
        self.v.wander.bare.remove(&t.host);
        self.player.send(PlayerCommand::Guests(Guest::TakeBack));
        ctx.close_toast(t.number);
        true
    }

    // ----- how it looks -----

    /// The star on the symbol for shuffle, which is `size` large and stands at `at`.
    pub fn shuffle_star(&self, ui: &mut Ui, key: &str, on: bool, at: Vec2, size: f32) {
        let id = ui.make_id(("shuffle-star", key));
        let tuning = match css::skin() {
            Skin::Glass => Tuning::new(0.5, 0.55),
            Skin::Spotify => Tuning::new(0.16, 1.),
            Skin::Apple => Tuning::new(0.42, 0.9),
        };
        let t = ui.ctx.animate_bool(id, on && self.smart_shuffled(), tuning).max(0.);
        if t < 0.01 {
            return;
        }
        let turn = if css::skin() == Skin::Glass { (1. - t) * -1.6 } else { 0. };
        // Above the end of the upper line, where the arrows leave room.
        let at = at + vec2(-0.17, -0.44) * size;
        let z = size * 0.5 * if css::spotify() { lerp(0.8, 1., t) } else { t };
        ui.painter().turned(turn, |p| p.icon(at, z, Icon::Spark, accent_color().fade(t.min(1.))))
    }
    /// The star before the artist of a song that was slipped in. Returns the room it takes.
    pub fn guest_star(&self, ui: &mut Ui, a: Rect, h: f32) -> f32 {
        let size = if css::apple() { 16. } else { 18. };
        // The symbol has some room around it.
        let at = vec2(a.left() + size * 0.32, a.center().y);
        let turn = if ui.ctx.theme.reduce_motion || css::spotify() { 0. } else { h * std::f32::consts::FRAC_PI_2 };
        ui.painter().turned(turn, |p| p.icon(at, size, Icon::Sparkles, accent_color()));
        size
    }
    /// The same next to the song that plays, if it is one. Returns what is left of the line.
    pub fn playing_star(&self, ui: &mut Ui, a: Rect) -> Rect {
        if !self.guest_plays() {
            return a;
        }
        let b = sub(a, 0., 0., STAR, a.height());
        let over = ui.ctx.input.pointer.is_some_and(|p| b.contains(p) && ui.clip.contains(p));
        let id = ui.make_id("playing-star");
        let h = ui.ctx.animate_bool(id, over, Tuning::SMOOTH).clamp(0., 1.);
        let w = self.guest_star(ui, a, h);
        if over {
            tooltip(ui.ctx, id, b, tr("This song is not from the list"))
        }
        sub(a, w, 0., (a.width() - w).max(0.), a.height())
    }
    pub fn guest_plays(&self) -> bool {
        self.local.guests.plays && self.remote_target().is_none()
    }
    /// Where the button is that throws a guest out of the queue.
    fn out_button(b: Rect) -> Rect {
        let x = if css::spotify() { sidebar::row_menu(b).left() - 14. } else { b.right() - 26. };
        Rect::from_center_size(vec2(x, b.center().y), Vec2::splat(28.))
    }
    /// That button for all guests among these rows. Returns whether one was pressed.
    pub fn out_buttons(&mut self, ui: &mut Ui, rows: &[(Rect, Id, Track)]) -> bool {
        let frame = ui.ctx.frame;
        if self.v.wander.rows.0 != frame {
            self.v.wander.rows = (frame, Vec::new())
        }
        let mut pressed = None;
        for (b, id, t) in rows {
            self.v.wander.rows.1.push((*b, *id, t.uri.clone()));
            if !b.intersects(&ui.clip) {
                continue;
            }
            let a = Self::out_button(*b);
            let (r, h) = hit(ui, ("throw-out", &t.uri), a, &tf("Throw out {title}", &[("title", &t.title)]));
            let near = ui.ctx.input.pointer.is_some_and(|p| b.contains(p) && ui.clip.contains(p)) || ui.ctx.shows_focus(r.id);
            let shown = ui.ctx.animate_bool(r.id.with("near"), near, Tuning::SNAP).clamp(0., 1.);
            if shown > 0.01 {
                ui.painter().fill(a.shrink(1.), Corner::Capsule, Color::white(0.12 * h * shown));
                ui.painter().icon(a.center(), 15. * (0.7 + 0.3 * shown), Icon::Close, muted_color().lerp(text_color(), h).fade(shown));
                if r.hovered {
                    tooltip(ui.ctx, r.id, a, tr("Throw out"))
                }
            }
            if r.clicked() {
                pressed = Some(t.uri.clone())
            }
        }
        if let Some(uri) = &pressed {
            self.throw_out(ui.ctx, uri)
        }
        pressed.is_some()
    }
    /// The key that removes songs, with the pointer or the keyboard on a guest in the queue.
    pub fn throw_out_here(&mut self, ctx: &mut Context) -> bool {
        let (frame, rows) = &self.v.wander.rows;
        if frame + 2 < ctx.frame {
            return false;
        }
        let on = |(b, id, _): &&(Rect, Id, String)| ctx.has_focus(*id) || ctx.key_focus().is_none() && ctx.input.pointer.is_some_and(|p| b.contains(p));
        let Some(uri) = rows.iter().find(on).map(|r| r.2.clone()) else { return false };
        self.throw_out(ctx, &uri);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str) -> Track {
        Track { uri: format!("spotify:track:{id}"), title: id.into(), playable: true, ..Default::default() }
    }
    /// The queue `s`: a letter is a song of the list, a star before it a guest, a plus one that was queued and a dot
    /// a similar song.
    fn queue(s: &str) -> Vec<UpcomingItem> {
        let one = |(n, w): (usize, &str)| {
            let source = match w.as_bytes()[0] {
                b'*' => UpcomingSource::Guest(n),
                b'+' => UpcomingSource::UserQueue(n),
                b'.' => UpcomingSource::Autoplay(n),
                _ => UpcomingSource::Context(n),
            };
            UpcomingItem { source, track: song(w.trim_start_matches(['*', '+', '.'])) }
        };
        s.split_whitespace().enumerate().map(one).collect()
    }
    fn at(playing: Option<&str>, coming: &str, since: usize, bare: &[&str]) -> String {
        let (playing, coming) = (playing.map(song), queue(coming));
        let bare = bare.iter().map(|b| format!("spotify:track:{b}")).collect();
        places(playing.as_ref(), &coming, since, 3, &bare).iter().map(|t| t.title.as_str()).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_guest_comes_after_every_third_song() {
        assert_eq!(at(Some("a"), "b c d e f g h", 1, &[]), "c f");
        assert_eq!(at(Some("c"), "d e f g h", 3, &[]), "c f", "also right behind the one that plays");
        assert_eq!(at(Some("a"), "b c *x d e f *y g h", 1, &[]), "", "all are there");
        assert_eq!(at(Some("a"), "b c *x d e f g h", 1, &[]), "f");
        assert_eq!(at(None, "d e f g", 0, &[]), "f", "while a guest plays");
    }
    #[test]
    fn nobody_comes_where_there_is_no_place() {
        assert_eq!(at(Some("a"), "b c", 1, &[]), "", "behind the last song");
        assert_eq!(at(Some("a"), "b c .m .n .o", 1, &[]), "", "or among similar ones");
        assert_eq!(at(Some("a"), "+q +r +s b c d", 1, &[]), "c", "what was queued does not count");
        assert_eq!(at(Some("a"), "b c d e f g h", 1, &["c"]), "f", "the place of one that was thrown out stays empty");
        assert_eq!(at(None, "d", 7, &[]), "", "behind a song that is not of the list");
    }
}
