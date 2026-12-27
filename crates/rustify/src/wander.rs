//! Songs that are slipped in between those of what plays. Smart Shuffle brings some that fit the whole playlist, and a
//! guest DJ others that go with the song before them, in a way that the listener picks. The list itself stays as it is,
//! a small star marks each guest, and one press throws it out again.
//!
//! The player only keeps their places. Where one is missing and which song it is, is found out here.
use super::*;
use rust_glass::geometry::lerp;
use rust_glass::widgets::popup::{popup, popup_shown, tooltip};
use rustify_core::company::{company, Kin};
use rustify_player::{Guest, UpcomingItem, UpcomingSource};

/// So many songs of the list can be played between two guests, and which of those is usual.
const EVERY: [usize; 3] = [2, 3, 5];
const USUAL: usize = 3;
/// How many songs are asked for at once, and how few of them are left when more are asked for.
const ASKED: usize = 40;
const FEW: usize = 6;
/// More places than that are not planned ahead, and not more than these if each needs songs of its own.
const AHEAD: usize = 16;
const SOON: usize = 3;
/// Songs that are offered for one place. The first that may come takes it.
const OFFERS: usize = 4;
/// Seconds until songs that were offered and did not come are given up.
const TAKES: f64 = 1.;
/// Seconds until somebody who had nothing is asked again.
const AGAIN: f64 = 180.;
/// Room the star takes before the name of an artist.
pub const STAR: f32 = 18.;
/// Width of the panel, and the height of its lines.
const WIDTH: f32 = 300.;
const ROW: f32 = 38.;

pub enum News {
    /// Songs that were looked for.
    Found(Key, Vec<Track>),
}

/// What the guest DJ goes by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Host {
    #[default]
    Nobody,
    Near,
    Artist,
    Years,
    Far,
    /// All of them are close to one song.
    One,
}
/// How the listener wants it.
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Choice {
    pub host: Host,
    /// Songs of the list between two guests, or 0 for the usual number.
    every: usize,
    one: Option<Track>,
}
impl Choice {
    fn every(&self) -> usize {
        if EVERY.contains(&self.every) { self.every } else { USUAL }
    }
    fn source(&self) -> Option<Source> {
        let kin = match self.host {
            Host::Nobody => return None,
            Host::One => return self.one.clone().map(Source::One),
            Host::Near => Kin::Near,
            Host::Artist => Kin::Artist,
            Host::Years => Kin::Years,
            Host::Far => Kin::Far,
        };
        Some(Source::Song(kin))
    }
}
/// Where guests come from: songs that fit the whole list, that are close to one song, or that go with the one before.
#[derive(Clone)]
enum Source {
    List,
    One(Track),
    Song(Kin),
}
impl Source {
    /// What songs are looked for behind this one.
    fn key(&self, list: &str, before: &Track) -> Key {
        match self {
            Self::List => Key::List(list.into()),
            Self::One(t) => Key::Song(Kin::Near, t.uri.clone()),
            Self::Song(kin) => Key::Song(*kin, before.uri.clone()),
        }
    }
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::List, Self::List) => true,
            (Self::One(a), Self::One(b)) => a.uri == b.uri,
            (Self::Song(a), Self::Song(b)) => a == b,
            _ => false,
        }
    }
}
#[derive(Clone, PartialEq, Eq)]
pub enum Key {
    List(String),
    Song(Kin, String),
}

/// Songs that can come, the best ones first.
struct Pool {
    key: Key,
    songs: Vec<Track>,
    /// Somebody looks for more, and when the last answer had nothing new.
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
    /// Where songs come from at the moment, if any do.
    source: Option<Source>,
    revision: u64,
    pools: Vec<Pool>,
    /// Those that played or were thrown out. They do not come again before the program is started anew.
    used: HashSet<String>,
    /// Songs of the list that stay without a guest, because theirs was thrown out.
    bare: HashSet<String>,
    /// The queue the last plan was made for. Nothing is planned again before that changes.
    planned: Option<Arc<Vec<UpcomingItem>>>,
    /// The songs that were offered last for a place, and when.
    offered: Vec<(String, Vec<String>, f64)>,
    /// A place is empty because nothing was found for it.
    lacks: bool,
    thrown: Option<Thrown>,
    /// The next row that is drawn is one of a guest.
    pub row: bool,
    /// The rows of guests in the queue, and the frame they are from.
    rows: (u64, Vec<(Rect, Id, String)>),
    /// The button of the panel, and when that was opened.
    button: Rect,
    pub button_id: Option<Id>,
    opened: f64,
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

#[cfg(feature = "lab")]
impl rustify_core::company::Company for journey::Fixture {
    async fn best_of(&self, artist: &str) -> Result<Vec<Track>, SpotifyError> {
        Ok(lab::fixture::all_tracks().into_iter().filter(|t| t.artists.iter().any(|a| a.uri == artist)).collect())
    }
    async fn days(&self, uris: &[String]) -> HashMap<String, u32> {
        lab::fixture::released(uris)
    }
}
impl Jobs {
    /// Looks for songs that fit a list, or go with this song. `skip` is only heeded for a list.
    fn find_guests(&self, key: Key, seed: Track, skip: Vec<String>) {
        let j = self.clone();
        tokio::spawn(async move {
            let songs = tokio::time::timeout(Duration::from_secs(30), j.guests(&key, &seed, &skip)).await.unwrap_or_default();
            j.send(Event::Wander(News::Found(key, songs)))
        });
    }
    async fn guests(&self, key: &Key, seed: &Track, skip: &[String]) -> Vec<Track> {
        #[cfg(feature = "lab")]
        if lab::fixture::active() {
            tokio::time::sleep(lab::fixture::LATENCY).await;
            return match key {
                Key::List(_) => lab::fixture::suggested(skip),
                Key::Song(kin, _) => company(&journey::Fixture, seed, *kin).await.unwrap_or_default(),
            };
        }
        let sp = SpClient::new(self.api.clone());
        match key {
            Key::List(list) => {
                let last = Some(seed.uri.as_str()).filter(|u| u.starts_with("spotify:track:"));
                rustify_core::suggest::songs_for(&sp, &self.api, list, last, skip, ASKED).await
            }
            Key::Song(kin, _) => company(&sp, seed, *kin).await.unwrap_or_default(),
        }
    }
}

/// How a line of a panel comes in and the light goes from one to the other.
struct Pace {
    later: f32,
    time: f32,
    way: f32,
    light: Tuning,
}
fn pace() -> Pace {
    match css::skin() {
        Skin::Glass => Pace { later: 0.03, time: 0.34, way: 9., light: Tuning::new(0.42, 0.68) },
        Skin::Spotify => Pace { later: 0.012, time: 0.12, way: 4., light: Tuning::new(0.16, 1.) },
        Skin::Apple => Pace { later: 0.022, time: 0.36, way: 0., light: Tuning::new(0.4, 1.) },
    }
}
/// How far the line `n` of a panel still is from its place, and how much of it is there, `since` seconds after that
/// was opened.
pub fn comes_in(ctx: &mut Context, since: f32, n: usize) -> (f32, f32) {
    let p = pace();
    let t = if ctx.theme.reduce_motion { 1. } else { ((since - 0.05 - p.later * n as f32) / p.time).clamp(0., 1.) };
    if t < 1. {
        ctx.request_repaint()
    }
    let e = if css::skin() == Skin::Glass { past::swing(t) } else { t * t * (3. - 2. * t) };
    (p.way * (1. - e), t)
}
/// Lines of which one is picked. The light behind that goes along when another one is.
fn choices<T: Copy + PartialEq + std::fmt::Debug>(ui: &mut Ui, since: f32, rows: &[(T, Icon, &str)], picked: T) -> Option<T> {
    let mut wish = None;
    let round = if css::spotify() { 4. } else { 10. };
    let at = rows.iter().position(|r| r.0 == picked).unwrap_or(0);
    let id = ui.make_id("choice");
    let y = ui.ctx.animate(id, at as f32 * ROW, pace().light);
    let all = row(ui, ROW * rows.len() as f32);
    ui.painter().fill(sub(all, 0., y, all.width(), ROW), round, accent_color().fade(0.17));
    let opacity = ui.opacity;
    for (n, (what, i, label)) in rows.iter().enumerate() {
        let a = sub(all, 0., ROW * n as f32, all.width(), ROW);
        let (r, h) = hit(ui, ("choice", format!("{what:?}")), a, label);
        let on = ui.ctx.animate_bool(r.id.with("on"), n == at, Tuning::SNAP).clamp(0., 1.);
        ui.painter().fill(a, round, Color::white(0.07 * h));
        let (off, there) = comes_in(ui.ctx, since, n);
        let b = a.translate(vec2(0., off));
        ui.opacity = opacity * there;
        let c = MUTED.lerp(WHITE, h).lerp(accent_color(), on);
        ui.painter().icon(vec2(b.left() + 23., b.center().y), 18., *i, c);
        text_snug(ui, sub(b, 44., 0., b.width() - 44. - 38., ROW), *label, 14., if n == at { Weight::Semibold } else { Weight::Medium }, WHITE);
        if on > 0.01 {
            ui.painter().icon(vec2(b.right() - 21., b.center().y), 16. * lerp(0.5, 1., on), Icon::Check, accent_color().fade(on))
        }
        ui.opacity = opacity;
        if let Some(node) = ui.ctx.access_edit(r.id) {
            node.toggled(n == at);
        }
        if r.clicked() {
            wish = Some(*what)
        }
    }
    wish
}

/// Tab goes from the button into the panel `id` that was drawn since `mark`, and Escape goes back to it.
pub fn focus_around(ctx: &mut Context, id: Id, mark: usize, button: Id) {
    let inside = ctx.focus_after(mark, button);
    let was = id.with("focus-inside");
    if ctx.popup_open(id) {
        ctx.set(was, inside)
    } else if ctx.get::<bool>(was) {
        ctx.set(was, false);
        if !ctx.input.pressed && !ctx.input.down {
            ctx.focus_with_keys(button)
        }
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

    /// Where guests come from now. What the listener picked in the panel goes before shuffle.
    fn guest_source(&self) -> Option<Source> {
        let a = &self.local;
        let smart = || (a.smart && a.shuffle && self.smart_fits()).then_some(Source::List);
        if self.extra.guests.host == Host::Nobody { smart() } else { self.extra.guests.source().filter(|_| self.takes_guests()) }
    }
    /// Keeps guests coming, as long as somebody wants them.
    pub fn wander_tick(&mut self, ctx: &mut Context) {
        let a = self.local.clone();
        if a.context_revision != self.v.wander.revision {
            self.v.wander.revision = a.context_revision;
            self.v.wander.bare.clear();
            self.v.wander.offered.clear();
            self.forget_thrown(ctx)
        }
        let source = self.guest_source();
        let was = self.v.wander.source.take();
        if source.is_some() != was.is_some() || source.as_ref().zip(was.as_ref()).is_some_and(|(a, b)| !a.same(b)) {
            // Those that wait came for another reason.
            if was.is_some() {
                self.forget_thrown(ctx)
            }
            self.send_guests_away();
            let s = &mut self.v.wander;
            s.pools.clear();
            s.bare.clear();
            s.lacks = false
        }
        self.v.wander.source = source.clone();
        let Some(source) = source.filter(|_| a.now_playing.is_some()) else { return };
        if !self.v.wander.planned.as_ref().is_some_and(|p| Arc::ptr_eq(p, &a.upcoming)) {
            let mut s = std::mem::take(&mut self.v.wander);
            s.planned = Some(a.upcoming.clone());
            self.plan(ctx.time, &a, &source, &mut s);
            self.v.wander = s
        }
    }
    /// Lets all go that did not play yet. Others are only looked for once the queue is without them.
    fn send_guests_away(&mut self) {
        let coming = &self.local.upcoming;
        let any = coming.iter().any(|u| matches!(u.source, UpcomingSource::Guest(_)));
        self.v.wander.planned = any.then(|| coming.clone());
        self.v.wander.offered.clear();
        self.player.send(PlayerCommand::Guests(Guest::Leave))
    }
    fn plan(&mut self, now: f64, a: &rustify_player::PlayerState, source: &Source, s: &mut State) {
        s.used.extend(a.now_playing.iter().filter(|_| a.guests.plays).map(|t| t.uri.clone()));
        let mut there: HashSet<String> = a.upcoming.iter().map(|u| u.track.uri.clone()).collect();
        if let Some((_, _, songs)) = self.pages.get(&Route::item(&a.context_uri)).and_then(|p| p.playback()) {
            there.extend(songs.iter().map(|t| t.uri.clone()))
        }
        // A song that somebody put in the queue is not one of the list.
        let playing = a.now_playing.as_ref().filter(|t| !a.guests.plays && t.uri == a.context_song);
        let (own, every) = match source {
            Source::List => (false, USUAL),
            Source::One(_) => (false, self.extra.guests.every()),
            Source::Song(_) => (true, self.extra.guests.every()),
        };
        let mut places = places(playing, &a.upcoming, a.guests.since, every, &s.bare);
        places.retain(|t| !own || t.uri.starts_with("spotify:track:"));
        places.truncate(if own { SOON } else { AHEAD });
        let mut come: Vec<(String, Track)> = Vec::new();
        s.lacks = false;
        // Where some genres are left out, nobody comes before that of his songs is known.
        if !self.extra.tuned_out.is_empty() {
            let new: Vec<Track> = s.pools.iter().flat_map(|p| &p.songs).filter(|t| !self.v.moods.tags.contains_key(&t.uri)).cloned().collect();
            self.ask_facts(columns::TAGS, &new)
        }
        let asks = !self.extra.tuned_out.is_empty() && self.v.facts.waiting(columns::TAGS);
        let unknown = |t: &Track| asks && !self.v.moods.tags.contains_key(&t.uri);
        for host in &places {
            let key = source.key(&a.context_uri, host);
            if !s.pools.iter().any(|p| p.key == key) {
                s.pools.push(Pool { key: key.clone(), songs: Vec::new(), asks: false, dry: None })
            }
            let Some(pool) = s.pools.iter_mut().find(|p| p.key == key) else { continue };
            // The player refused these, as it knows songs of the list that are not on any page here.
            if let Some(n) = s.offered.iter().position(|o| o.0 == host.uri && now - o.2 > TAKES) {
                s.used.extend(s.offered.remove(n).1)
            }
            pool.songs.retain(|t| !s.used.contains(&t.uri) && !there.contains(&t.uri));
            let fits = |t: &&Track| !come.iter().any(|c| c.1.uri == t.uri) && !self.track_blocked(t) && !self.is_ai_song(t) && !self.heard_lately(t) && !self.tuned_out(&t.uri) && !unknown(t);
            let songs: Vec<Track> = pool.songs.iter().filter(fits).take(OFFERS).cloned().collect();
            let left = pool.songs.iter().filter(fits).count() - songs.len();
            let waits = pool.dry.is_some_and(|at| now - at < AGAIN);
            // What goes with a song is found at once. For a list there is always more.
            if !pool.asks && !waits && !asks && if own { songs.is_empty() } else { left < FEW } {
                pool.asks = true;
                let seed = if let Source::One(t) = source { t.clone() } else { (*host).clone() };
                let skip = there.iter().chain(&s.used).cloned().chain(pool.songs.iter().map(|t| t.uri.clone())).collect();
                self.jobs.find_guests(key, seed, skip)
            }
            s.lacks |= songs.is_empty() && !pool.asks && !asks;
            if !songs.is_empty() && !s.offered.iter().any(|o| o.0 == host.uri) {
                s.offered.push((host.uri.clone(), songs.iter().map(|t| t.uri.clone()).collect(), now))
            }
            come.extend(songs.into_iter().map(|t| (host.uri.clone(), t)))
        }
        let keys: Vec<Key> = places.iter().map(|h| source.key(&a.context_uri, h)).collect();
        s.pools.retain(|p| p.asks || keys.contains(&p.key));
        s.offered.retain(|o| places.iter().any(|h| h.uri == o.0));
        if !come.is_empty() {
            self.player.send(PlayerCommand::Guests(Guest::Come { revision: a.context_revision, songs: come }))
        }
    }
    /// Looks again who may come, as the genres say something else.
    pub fn wander_anew(&mut self) {
        self.v.wander.planned = None
    }
    pub fn wander_news(&mut self, ctx: &mut Context, news: News) {
        let News::Found(key, songs) = news;
        let s = &mut self.v.wander;
        let Some(pool) = s.pools.iter_mut().find(|p| p.key == key) else { return };
        pool.asks = false;
        let new: Vec<Track> = songs.into_iter().filter(|t| !s.used.contains(&t.uri) && !pool.songs.iter().any(|p| p.uri == t.uri)).collect();
        if new.is_empty() {
            pool.dry = Some(ctx.time);
            let nobody = pool.songs.is_empty() && !self.local.upcoming.iter().any(|u| matches!(u.source, UpcomingSource::Guest(_)));
            if nobody && matches!(key, Key::List(_)) {
                ctx.toast(Some(Icon::Info), tr("No songs were found that fit this playlist."))
            }
        }
        pool.songs.extend(new);
        s.planned = None;
        ctx.request_repaint()
    }

    // ----- the panel of the guest DJ -----

    fn guests_id() -> Id {
        Id::new("guest-dj")
    }
    /// Whether there is anything for the button to do.
    pub fn has_guest_button(&self) -> bool {
        self.takes_guests() && self.local.now_playing.is_some()
    }
    pub fn guest_button(&mut self, ui: &mut Ui, a: Rect) {
        self.v.wander.button = a;
        self.v.wander.button_id = Some(ui.make_id("guest-dj"));
        if icon(ui, "guest-dj", a, Icon::Sparkles, tr("Guest DJ"), self.extra.guests.host != Host::Nobody) {
            ui.ctx.toggle_popup(Self::guests_id());
            self.v.wander.opened = ui.ctx.time
        }
    }
    /// The song that others are to be close to.
    fn close_to(&self) -> Option<Track> {
        let g = &self.extra.guests;
        let now = self.local.now_playing.as_ref().filter(|t| t.uri.starts_with("spotify:track:"));
        if g.host == Host::One { g.one.as_ref().or(now) } else { now.or(g.one.as_ref()) }.cloned()
    }
    pub fn set_guests(&mut self, host: Host) {
        if host == Host::One {
            let one = self.close_to();
            if one.is_none() {
                return;
            }
            self.extra.guests.one = one
        }
        self.extra.guests.host = host;
        self.save()
    }
    pub fn guest_panel(&mut self, ctx: &mut Context) {
        let id = Self::guests_id();
        let from = std::mem::take(&mut self.v.wander.button);
        if !popup_shown(ctx, id) {
            return;
        }
        if !from.is_positive() && ctx.popup_open(id) {
            return ctx.set_popup(id, false);
        }
        let since = (ctx.time - self.v.wander.opened) as f32;
        let close = self.close_to();
        let title = close.as_ref().map(|t| tf("Close to {title}", &[("title", &t.title)]));
        let mut rows = vec![
            (Host::Nobody, Icon::Close, tr("Off")),
            (Host::Near, Icon::Music, tr("Similar songs")),
            (Host::Artist, Icon::User, tr("One more by the artist")),
            (Host::Years, Icon::Clock, tr("From the same years")),
            (Host::Far, Icon::Journey, tr("Less similar songs")),
        ];
        rows.extend(title.as_deref().map(|t| (Host::One, Icon::Pin, t)));
        let picked = self.extra.guests.host;
        let mut wish = None;
        let mark = ctx.focus_mark();
        popup(ctx, id, from, WIDTH.min(ctx.screen.width() - 24.), |ui| {
            ui.spacing = 0.;
            let a = row(ui, 48.);
            text(ui, sub(a, 12., 5., a.width() - 24., 20.), tr("Guest DJ"), 14.5, Weight::Semibold, WHITE);
            text_snug(ui, sub(a, 12., 25., a.width() - 24., 18.), tr("Slips in songs. The list stays as it is."), 12.5, Weight::Regular, MUTED);
            wish = choices(ui, since, &rows, picked);
            ui.space(6.);
            let a = row(ui, 40.);
            let on = picked != Host::Nobody;
            let id = ui.make_id("between-there");
            let t = ui.ctx.animate_bool(id, on, Tuning::SNAP).clamp(0., 1.);
            let before = (ui.enabled, ui.opacity);
            (ui.enabled, ui.opacity) = (before.0 && on, before.1 * lerp(0.75, 1., t));
            let words = EVERY.map(|n| n.to_string());
            let words: Vec<&str> = words.iter().map(String::as_str).collect();
            let mut at = EVERY.iter().position(|n| *n == self.extra.guests.every()).unwrap_or(1);
            text_snug(ui, sub(a, 12., 0., a.width() - 132., 36.), tr("Songs between guests"), 13.5, Weight::Medium, WHITE);
            let b = sub(a, a.width() - 114., 2., 106., 34.);
            if ui.in_rect("between", b, |ui| ui.add(Segmented::new(&mut at, &words).width(b.width()).scale(0.9))).changed() {
                self.extra.guests.every = EVERY[at];
                // Those that wait are too close to each other, or too far.
                self.send_guests_away();
                self.save()
            }
            (ui.enabled, ui.opacity) = before;
            self.guests_told(ui)
        });
        if let Some(button) = self.v.wander.button_id {
            focus_around(ctx, id, mark, button)
        }
        if let Some(host) = wish.filter(|h| *h != picked) {
            self.set_guests(host)
        }
    }
    /// What becomes of the search for them, as long as nobody comes.
    fn guests_told(&mut self, ui: &mut Ui) {
        let s = &self.v.wander;
        let none = !self.local.upcoming.iter().any(|u| matches!(u.source, UpcomingSource::Guest(_)));
        let on = self.extra.guests.host != Host::Nobody && s.source.is_some() && none;
        let say = if !on {
            None
        } else if s.pools.iter().any(|p| p.asks) {
            Some(tr("Looking for songs…"))
        } else if s.lacks {
            Some(tr("Nothing was found for the next songs."))
        } else {
            None
        };
        let id = ui.make_id("guests-told");
        let t = ui.ctx.animate_bool(id, say.is_some(), Tuning::SMOOTH).clamp(0., 1.);
        if let Some(s) = say {
            ui.ctx.set(id.with("s"), s)
        }
        if t > 0.01 {
            let a = row(ui, 26. * t);
            let s: &str = ui.ctx.get(id.with("s"));
            text(ui, sub(a, 12., 0., a.width() - 24., 22.), s, 12.5, Weight::Regular, MUTED.fade(t))
        }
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
