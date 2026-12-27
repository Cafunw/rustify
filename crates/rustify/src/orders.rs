//! What other programs on this computer ask of the player, in words: the command line and the local address
//! both send these orders. They come in through a channel, because only the thread of the window may touch
//! the player, and that one also works while the window is hidden.
//!
//! Orders and answers are English on every computer: scripts read them.
use super::*;
use tokio::sync::{oneshot, watch};

/// A number that is given whole, or as a step from where it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Amount {
    To(f64),
    By(f64),
}
/// The kinds of things that can be looked for by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Song,
    Album,
    Artist,
    Playlist,
}
pub enum Order {
    PlayPause,
    Play,
    Pause,
    Next,
    Previous,
    /// In percent.
    Volume(Amount),
    Mute,
    /// In milliseconds.
    Seek(Amount),
    Shuffle(bool),
    Repeat(RepeatMode),
    Like(bool),
    /// Plays what a link leads to or what has this name, or puts it into the queue.
    Find { what: String, kind: Option<Kind>, queue: bool },
    /// The answer to it. Only the player itself says this.
    Found { page: Box<Page>, queue: bool },
    Transfer(String),
    Devices,
    Now,
    Show,
}
/// Name, what comes after it, and what it does.
pub const ORDERS: [(&str, &str, &str); 20] = [
    ("play-pause", "", "Pause, or go on"),
    ("play", "[name or link]", "Go on, or play a song, an album, an artist or a playlist"),
    ("pause", "", "Pause"),
    ("next", "", "Next song"),
    ("previous", "", "Previous song"),
    ("volume", "40 | +5 | -5", "Set the volume in percent, or change it"),
    ("mute", "", "Mute, or take that back"),
    ("seek", "1:30 | +10 | -10", "Go to a place in the song, or by some seconds"),
    ("shuffle", "on | off", "Shuffle"),
    ("repeat", "off | all | one", "Repeat"),
    ("like", "", "Add the song to Liked Songs"),
    ("unlike", "", "Remove the song from Liked Songs"),
    ("play-search", "<name>", "Play what a search for the name finds"),
    ("queue", "<name or link>", "Add a song or an album to the queue"),
    ("transfer", "<device>", "Play on another device, or \"here\""),
    ("devices", "", "List the devices"),
    ("now-playing", "", "Say what is playing"),
    ("show", "", "Bring the window to the front"),
    ("events", "", "Say what is playing, and again each time that changes"),
    ("help", "", "List all of this"),
];
/// Longer than any name or link.
const LONGEST: usize = 500;

/// Reads `90`, `1:30`, `1:02:03` or `90000ms`, in milliseconds.
fn time(text: &str) -> Option<f64> {
    let whole = |s: &str| s.parse::<f64>().ok().filter(|n| n.is_finite() && *n >= 0. && *n <= 1e9);
    if let Some(ms) = text.strip_suffix("ms") {
        return whole(ms.trim());
    }
    let parts: Vec<f64> = text.strip_suffix('s').unwrap_or(text).split(':').map(whole).collect::<Option<_>>()?;
    (parts.len() <= 3).then(|| parts.iter().fold(0., |all, n| all * 60. + n) * 1000.)
}
fn amount(text: &str, read: impl Fn(&str) -> Option<f64>) -> Option<Amount> {
    // A minus of another kind comes from copied text.
    Some(match text.strip_prefix(['-', '\u{2212}']) {
        Some(rest) => Amount::By(-read(rest)?),
        None => match text.strip_prefix('+') {
            Some(rest) => Amount::By(read(rest)?),
            None => Amount::To(read(text)?),
        },
    })
}
impl Kind {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "song" | "track" => Self::Song,
            "album" => Self::Album,
            "artist" => Self::Artist,
            "playlist" => Self::Playlist,
            _ => return None,
        })
    }
}
impl Order {
    /// Reads an order. What is wrong with it is said in one line.
    pub fn parse(name: &str, value: &str, kind: Option<Kind>) -> Result<Self, String> {
        let value = value.trim();
        if value.chars().count() > LONGEST {
            return Err(format!("{name}: too long"));
        }
        let usage = || {
            let how = ORDERS.iter().find(|o| o.0 == name).map_or("", |o| o.1);
            format!("usage: {name} {how}")
        };
        let find = |queue| Self::Find { what: value.to_owned(), kind, queue };
        let order = match name {
            "play-pause" => Self::PlayPause,
            "play" if value.is_empty() => Self::Play,
            "play" | "play-search" | "queue" if !value.is_empty() => return Ok(find(name == "queue")),
            "pause" => Self::Pause,
            "next" => Self::Next,
            "previous" => Self::Previous,
            "volume" => {
                let read = |s: &str| s.strip_suffix('%').unwrap_or(s).trim().parse::<f64>().ok().filter(|n| (0. ..=100.).contains(n));
                return amount(value, read).map(Self::Volume).ok_or_else(usage);
            }
            "mute" => Self::Mute,
            "seek" => return amount(value, time).map(Self::Seek).ok_or_else(usage),
            "shuffle" => {
                return match value {
                    "on" | "true" => Ok(Self::Shuffle(true)),
                    "off" | "false" => Ok(Self::Shuffle(false)),
                    _ => Err(usage()),
                }
            }
            "repeat" => {
                return match value {
                    "off" => Ok(Self::Repeat(RepeatMode::Off)),
                    "all" => Ok(Self::Repeat(RepeatMode::Context)),
                    "one" => Ok(Self::Repeat(RepeatMode::Track)),
                    _ => Err(usage()),
                }
            }
            "like" => Self::Like(true),
            "unlike" => Self::Like(false),
            "transfer" if !value.is_empty() => return Ok(Self::Transfer(value.to_owned())),
            "devices" => Self::Devices,
            "now-playing" => Self::Now,
            "show" => Self::Show,
            _ if ORDERS.iter().any(|o| o.0 == name) => return Err(usage()),
            _ => return Err(format!("unknown command: {}", name.chars().take(40).collect::<String>())),
        };
        if value.is_empty() { Ok(order) } else { Err(usage()) }
    }
}

/// What came of an order.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Answer {
    pub ok: bool,
    /// A line for people. Empty when there is nothing to say.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}
impl Answer {
    fn done() -> Self {
        Self::said("")
    }
    fn said(message: impl Into<String>) -> Self {
        Self { ok: true, message: message.into(), data: None }
    }
    pub fn no(message: impl Into<String>) -> Self {
        Self { ok: false, message: message.into(), data: None }
    }
}

/// What plays, as others read it.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct State {
    /// `playing`, `paused` or `stopped`.
    pub status: &'static str,
    pub title: String,
    pub artist: String,
    pub artists: Vec<String>,
    pub album: String,
    pub uri: Option<String>,
    pub url: Option<String>,
    pub cover: Option<String>,
    pub liked: bool,
    pub duration_ms: u64,
    /// Where it was at `time_ms`, which counts the milliseconds since 1970. It goes on from there while the
    /// status is `playing`.
    pub position_ms: u64,
    pub time_ms: u64,
    pub volume: u8,
    pub shuffle: bool,
    pub repeat: &'static str,
    /// The other device that plays, if it is not this computer.
    pub device: Option<String>,
}
/// So much may the place in the song be off before that is worth telling.
const JUMP: i64 = 1500;

impl State {
    /// Whether `next` is what everybody expects who has seen this.
    fn goes_on(&self, next: &Self) -> bool {
        let same = Self { position_ms: self.position_ms, time_ms: self.time_ms, ..next.clone() };
        let gone = if self.status == "playing" { next.time_ms as i64 - self.time_ms as i64 } else { 0 };
        same == *self && (self.position_ms as i64 + gone - next.position_ms as i64).abs() < JUMP
    }
    /// It in one line, for people.
    pub fn line(&self) -> String {
        if self.title.is_empty() {
            return "Nothing is playing".into();
        }
        let artist = if self.artist.is_empty() { String::new() } else { format!("{} - ", self.artist) };
        let times = format!("{} / {}", format_ms(self.position_ms), format_ms(self.duration_ms));
        format!("{artist}{} [{}, {times}]", self.title, self.status)
    }
}

pub struct Ask {
    pub order: Order,
    pub answer: oneshot::Sender<Answer>,
}
/// The way to the player for those who take orders from outside.
#[derive(Clone)]
pub struct Line {
    asks: mpsc::Sender<Ask>,
    state: watch::Sender<Arc<State>>,
}
/// The other end of it, next to the player.
pub struct Office {
    asks: mpsc::Receiver<Ask>,
    line: Line,
    /// When the state is looked at again.
    next: Instant,
}
/// How often the state is looked at while somebody wants to hear of it.
const LOOK: Duration = Duration::from_millis(200);
/// The player has done what it was told by then.
const DONE: Duration = Duration::from_millis(80);

impl Line {
    /// Has the player do it. Looking something up can take a while.
    pub async fn ask(&self, order: Order) -> Answer {
        let (answer, wait) = oneshot::channel();
        if self.asks.send(Ask { order, answer }).is_err() {
            return Answer::no("Rustify is closing");
        }
        tray::wake();
        let answer = match tokio::time::timeout(Duration::from_secs(45), wait).await {
            Ok(Ok(answer)) => answer,
            _ => return Answer::no("Rustify did not answer"),
        };
        if self.state.receiver_count() > 0 {
            tokio::spawn(async {
                tokio::time::sleep(DONE).await;
                tray::wake()
            });
        }
        answer
    }
    /// Hears of each change.
    pub fn follow(&self) -> watch::Receiver<Arc<State>> {
        let all = self.state.subscribe();
        tray::wake();
        all
    }
}
impl Office {
    pub fn new() -> Self {
        let (tx, asks) = mpsc::channel();
        Self { asks, line: Line { asks: tx, state: watch::channel(Arc::default()).0 }, next: Instant::now() }
    }
    pub fn line(&self) -> &Line {
        &self.line
    }
    /// Does what was asked. Returns whether the window is to come to the front.
    pub fn work(&mut self, ctx: &mut Context, desk: Option<&mut Desk>) -> bool {
        let mut show = false;
        let Some(desk) = desk else {
            while let Ok(Ask { order, answer }) = self.asks.try_recv() {
                let own = matches!(order, Order::Show);
                show |= own;
                let _ = answer.send(if own { Answer::done() } else { Answer::no("Sign in to Rustify first") });
            }
            return show;
        };
        let mut fresh = false;
        while let Ok(Ask { order, answer }) = self.asks.try_recv() {
            if !std::mem::replace(&mut fresh, true) {
                desk.look_at_player(ctx)
            }
            show |= matches!(order, Order::Show);
            if let Some((answer, said)) = desk.obey(ctx, order, answer, &self.line) {
                let _ = answer.send(said);
            }
            self.next = Instant::now() + DONE * 3 / 4
        }
        self.tell(Some(ctx), desk);
        show
    }
    /// Tells those who listen what changed.
    pub fn tell(&mut self, ctx: Option<&mut Context>, desk: &mut Desk) {
        desk.v.api.follow(desk.extra.control, desk.extra.control_port, &self.line);
        let now = Instant::now();
        if self.line.state.receiver_count() == 0 || now < self.next {
            return;
        }
        self.next = now + LOOK;
        // What another device plays is only seen from there.
        if ctx.is_none() && !desk.v.connect_remote.is_empty() {
            self.next = now;
            return tray::wake();
        }
        if let Some(ctx) = ctx.filter(|_| desk.v.behind) {
            desk.look_at_player(ctx)
        }
        let state = desk.playing_state();
        self.line.state.send_if_modified(|old| {
            let changed = !old.goes_on(&state);
            if changed {
                *old = Arc::new(state)
            }
            changed
        });
    }
}

#[cfg(test)]
impl Office {
    /// A player for tests: it always plays the same song, and says which orders it was given.
    pub fn answer_all(self) -> mpsc::Receiver<&'static str> {
        let (tx, heard) = mpsc::channel();
        let state = State { status: "playing", title: "Water".into(), artist: "Vera".into(), duration_ms: 90_000, repeat: "off", ..Default::default() };
        self.line.state.send_replace(Arc::new(state.clone()));
        std::thread::spawn(move || {
            while let Ok(Ask { order, answer }) = self.asks.recv() {
                let (name, data) = match order {
                    Order::Now => ("now", serde_json::to_value(&state).ok()),
                    Order::Next => ("next", None),
                    Order::Volume(_) => ("volume", None),
                    Order::Find { .. } => ("find", None),
                    _ => ("other", None),
                };
                let _ = tx.send(name);
                let _ = answer.send(Answer { data, ..Answer::done() });
            }
        });
        heard
    }
}

/// Looks up what a link leads to, or the best thing with this name.
async fn look_up(j: &Jobs, what: &str, kind: Option<Kind>) -> Result<Page, String> {
    let fetch = |r: Route| async move {
        let page = tokio::time::timeout(Duration::from_secs(40), j.fetch(&r)).await;
        page.map_err(|_| "Spotify did not answer".to_owned())?.map_err(|e| friendly(&e.to_string()).to_owned())
    };
    if let Some(r) = Route::link(what) {
        let page = fetch(r).await?;
        return match page.first_list().and_then(Route::link) {
            Some(list) => fetch(list).await,
            None => Ok(page),
        };
    }
    if what.contains("://") || what.starts_with("spotify:") {
        return Err("Only links to Spotify work".into());
    }
    let Page::Search(found) = fetch(Route::Search(what.to_owned())).await? else { return Err(nothing(what)) };
    let first = |cards: &[Card]| cards.first().map(|c| c.uri.clone());
    let uri = match kind {
        None => match found.top {
            Some(TopResult::Track(t)) => return Ok(Page::Track(t)),
            Some(TopResult::Card(Card { track: Some(t), .. })) => return Ok(Page::Track(t)),
            // Somebody who is called like that has nothing to play.
            Some(TopResult::Card(c)) if matches!(Route::link(&c.uri), Some(Route::Item(..))) => Some(c.uri),
            _ => None,
        },
        Some(Kind::Song) => None,
        Some(Kind::Album) => return fetch(link(first(&found.albums), what)?).await,
        Some(Kind::Artist) => return fetch(link(first(&found.artists), what)?).await,
        Some(Kind::Playlist) => return fetch(link(first(&found.playlists), what)?).await,
    };
    match (uri, found.tracks.into_iter().next()) {
        (Some(uri), _) => fetch(link(Some(uri), what)?).await,
        (None, Some(t)) => Ok(Page::Track(t)),
        _ => Err(nothing(what)),
    }
}
fn nothing(what: &str) -> String {
    format!("Nothing found for \"{what}\"")
}
fn link(uri: Option<String>, what: &str) -> Result<Route, String> {
    uri.as_deref().and_then(Route::link).ok_or_else(|| nothing(what))
}
/// Which of the names is meant by `what`: the same one, or the only one that has it in it. Otherwise it says
/// whether there are several.
fn named(all: &[&str], what: &str) -> Result<usize, bool> {
    let what = what.trim().to_lowercase();
    if let Some(one) = all.iter().position(|name| name.trim().to_lowercase() == what) {
        return Ok(one);
    }
    let mut some = (0..all.len()).filter(|n| all[*n].to_lowercase().contains(&what));
    match (some.next(), some.next()) {
        (Some(one), None) => Ok(one),
        (one, _) => Err(one.is_some()),
    }
}
/// More songs than that are no longer something to put into a queue.
const QUEUED: usize = 200;

impl Desk {
    /// Does what was ordered, and returns the answer unless it takes longer.
    fn obey(&mut self, ctx: &mut Context, order: Order, answer: oneshot::Sender<Answer>, line: &Line) -> Option<(oneshot::Sender<Answer>, Answer)> {
        let a = self.audio.clone();
        let dj = a.context_uri == rustify_core::dj::URI;
        let idle = || Answer::no("Nothing is playing");
        let said = match order {
            Order::PlayPause => {
                self.toggle();
                Answer::done()
            }
            Order::Play => {
                if !a.is_on() {
                    self.toggle()
                }
                Answer::done()
            }
            Order::Pause => {
                if a.is_on() {
                    self.toggle()
                }
                Answer::done()
            }
            Order::Next | Order::Previous if a.now_playing.is_none() => idle(),
            Order::Next | Order::Previous => {
                self.skip(if matches!(order, Order::Next) { 1 } else { -1 });
                Answer::done()
            }
            Order::Volume(_) | Order::Mute if self.remote_volume_locked() => Answer::no("This device keeps its volume to itself"),
            Order::Volume(to) => {
                let volume = match to {
                    Amount::To(v) => v as f32 / 100.,
                    Amount::By(v) => a.volume + v as f32 / 100.,
                };
                self.set_volume_active(volume.clamp(0., 1.));
                Answer::done()
            }
            Order::Mute => {
                self.mute();
                Answer::done()
            }
            Order::Seek(_) if a.now_playing.is_none() || a.duration_ms == 0 => idle(),
            Order::Seek(to) => {
                let ms = match to {
                    Amount::To(ms) => ms,
                    Amount::By(ms) => a.position_ms as f64 + ms,
                };
                self.seek_active(ms.clamp(0., a.duration_ms.saturating_sub(1000) as f64) as u64);
                Answer::done()
            }
            Order::Shuffle(_) | Order::Repeat(_) if dj => Answer::no("The DJ decides the order of its set"),
            Order::Shuffle(on) => {
                match self.remote_target().map(str::to_owned) {
                    Some(id) => self.connect.set_shuffle(&id, on),
                    None => self.player.set_shuffle(on),
                }
                Answer::done()
            }
            Order::Repeat(mode) => {
                self.set_repeat_active(mode);
                Answer::done()
            }
            Order::Like(on) => match a.now_playing.clone() {
                Some(t) if changes::likeable(&t) => {
                    let title = t.title.clone();
                    Answer::said(format!("{}: {title}", self.like_ordered(ctx, t, on)))
                }
                Some(_) => Answer::no("Only songs from Spotify can be liked"),
                None => idle(),
            },
            Order::Find { what, kind, queue } => {
                // Search does not know the listener's own playlists.
                let own = match self.pages.get(&Route::library()).map(AsRef::as_ref) {
                    Some(Page::Library(l)) if matches!(kind, None | Some(Kind::Playlist)) && Route::link(&what).is_none() => {
                        let name = what.to_lowercase();
                        l.items.iter().find(|i| i.kind == LibraryKind::Playlist && i.name.trim().to_lowercase() == name).map(|i| i.uri.clone())
                    }
                    _ => None,
                };
                let (j, line) = (self.jobs.clone(), line.clone());
                // A name that is given to the queue is that of a song.
                let kind = kind.or(queue.then_some(Kind::Song));
                tokio::spawn(async move {
                    let said = match look_up(&j, own.as_deref().unwrap_or(&what), kind).await {
                        Ok(page) => line.ask(Order::Found { page: Box::new(page), queue }).await,
                        Err(e) => Answer::no(e),
                    };
                    let _ = answer.send(said);
                });
                return None;
            }
            Order::Found { page, queue } => match self.playable(&page).filter(|p| !p.2.is_empty()) {
                Some((label, uri, ts)) => self.play_found(&page, label, uri, ts, queue),
                None => Answer::no("There is nothing to play in it"),
            },
            Order::Transfer(to) => self.transfer_to(ctx, &to),
            Order::Devices => {
                let snap = self.v.connect.clone();
                let devices = snap.cluster.iter().flat_map(|c| {
                    c.devices.iter().map(|d| {
                        serde_json::json!({
                            "name": self.extra.device_name(d),
                            "active": d.id == c.active_device_id,
                            "here": d.is_self || d.id == snap.local_id,
                            "available": devices::ready(&snap, d),
                            "volume": (d.volume() * 100.).round() as u8,
                        })
                    })
                });
                Answer { data: Some(devices.collect()), ..Answer::done() }
            }
            Order::Now => {
                let state = self.playing_state();
                Answer { data: serde_json::to_value(&state).ok(), ..Answer::said(state.line()) }
            }
            Order::Show => Answer::done(),
        };
        Some((answer, said))
    }
    fn play_found(&mut self, page: &Page, label: String, uri: String, ts: Vec<Track>, queue: bool) -> Answer {
        let one = matches!(page, Page::Track(_) | Page::Episode(_));
        let Some(first) = ts.iter().find(|t| !self.track_blocked(t)).cloned() else {
            return Answer::no("This artist is blocked");
        };
        let name = if !one {
            label.clone()
        } else if first.artist_names.is_empty() {
            first.title.clone()
        } else {
            format!("{} by {}", first.title, first.artist_names)
        };
        if queue {
            let songs: Vec<_> = ts.iter().filter(|t| !self.track_blocked(t) && t.is_playable()).take(QUEUED).collect();
            songs.iter().for_each(|t| self.queue_track_active(t, false));
            Answer::said(format!("Added to the queue: {name}"))
        } else {
            if one { self.single(&first) } else { self.start(&label, &uri, &ts, 0) }
            Answer::said(format!("Playing {name}"))
        }
    }
    fn transfer_to(&mut self, ctx: &mut Context, to: &str) -> Answer {
        if self.extra.no_connect {
            return Answer::no("Other devices are turned off in Rustify");
        }
        let snap = self.v.connect.clone();
        let Some(cluster) = snap.cluster.as_ref().filter(|_| snap.connected) else { return Answer::no("Spotify Connect is offline") };
        let own = |d: &connect::DeviceView| d.is_self || d.id == snap.local_id;
        let device = if to.eq_ignore_ascii_case("here") {
            cluster.devices.iter().position(own).ok_or(false)
        } else {
            named(&cluster.devices.iter().map(|d| self.extra.device_name(d)).collect::<Vec<_>>(), to)
        };
        let device = match device {
            Ok(n) => &cluster.devices[n],
            Err(true) => return Answer::no(format!("Several devices are called like \"{to}\"")),
            Err(false) => return Answer::no(format!("There is no device called \"{to}\"")),
        };
        let name = self.extra.device_name(device).to_owned();
        if device.id == cluster.active_device_id {
            return Answer::said(format!("It plays on {name} already"));
        }
        if cluster.active_device_id.is_empty() {
            return Answer::no("There is no active playback to transfer");
        }
        if !devices::ready(&snap, device) {
            return Answer::no(format!("{name} cannot take the playback now"));
        }
        let paused = if cluster.active_device_id == snap.local_id { !self.audio.is_on() } else { !cluster.player.is_active_playing() };
        self.connect_transfer(ctx, &cluster.active_device_id, &device.id, paused);
        Answer::said(format!("Playing on {name}"))
    }
    fn playing_state(&self) -> State {
        let a = &self.audio;
        let mut state = State {
            status: if a.now_playing.is_none() { "stopped" } else if a.is_on() { "playing" } else { "paused" },
            time_ms: session::now_ms(),
            volume: (a.volume * 100.).round() as u8,
            shuffle: a.shuffle,
            repeat: match a.repeat {
                RepeatMode::Off => "off",
                RepeatMode::Context => "all",
                RepeatMode::Track => "one",
            },
            device: self.v.connect.cluster.as_ref().zip(self.remote_target()).and_then(|(c, id)| c.device(id)).map(|d| self.extra.device_name(d).to_owned()),
            ..Default::default()
        };
        if let Some(t) = &a.now_playing {
            // The address of a file on this computer is nobody's business.
            let uri = Some(&t.uri).filter(|u| u.starts_with("spotify:"));
            state.title = item_title(&t.uri, &t.title).to_owned();
            state.artist = t.artist_names.clone();
            state.artists = t.artists.iter().map(|a| a.name.clone()).collect();
            state.album = t.album.as_ref().map(|a| a.name.clone()).unwrap_or_default();
            state.url = uri.and_then(|u| u.strip_prefix("spotify:")).map(|u| format!("https://open.spotify.com/{}", u.replace(':', "/")));
            state.uri = uri.cloned();
            state.cover = t.art.pick(300).filter(|u| u.starts_with("https://"));
            state.liked = self.saved(&t.uri);
            state.duration_ms = if a.duration_ms > 0 { a.duration_ms } else { t.duration_ms };
            state.position_ms = a.position_ms.min(state.duration_ms)
        }
        state
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_are_read_as_people_write_them() {
        let read = |name: &str, value: &str| Order::parse(name, value, None);
        assert!(matches!(read("play-pause", ""), Ok(Order::PlayPause)));
        assert!(matches!(read("play", " "), Ok(Order::Play)));
        assert!(matches!(read("play", "water"), Ok(Order::Find { queue: false, .. })));
        assert!(matches!(read("queue", "water"), Ok(Order::Find { queue: true, .. })));
        for (value, wanted) in [("40", Amount::To(40.)), ("40%", Amount::To(40.)), ("+5", Amount::By(5.)), ("-5", Amount::By(-5.)), ("0", Amount::To(0.))] {
            assert!(matches!(read("volume", value), Ok(Order::Volume(v)) if v == wanted), "{value}");
        }
        for (value, ms) in [("90", 90_000.), ("1:30", 90_000.), ("1:02:03", 3_723_000.), ("90s", 90_000.), ("1500ms", 1500.), ("0.5", 500.)] {
            assert!(matches!(read("seek", value), Ok(Order::Seek(v)) if v == Amount::To(ms)), "{value}");
        }
        assert!(matches!(read("seek", "-10"), Ok(Order::Seek(Amount::By(ms))) if ms == -10_000.));
        assert!(matches!(read("repeat", "one"), Ok(Order::Repeat(RepeatMode::Track))));
        for (name, value) in [("volume", "loud"), ("volume", "140"), ("volume", ""), ("volume", "NaN"), ("seek", ""), ("seek", "1:2:3:4"), ("seek", "inf"), ("shuffle", ""), ("repeat", "two"), ("transfer", ""), ("queue", ""), ("play-search", ""), ("next", "3")] {
            assert!(read(name, value).is_err_and(|e| e.starts_with("usage: ")), "{name} {value}");
        }
        assert!(read("dance", "").is_err_and(|e| e.starts_with("unknown")));
        assert!(read("play", &"x".repeat(LONGEST + 1)).is_err());
        // Each one in the list is known. Two of them are answered by those who take the orders.
        for (name, how, _) in ORDERS.iter().filter(|o| !["events", "help"].contains(&o.0)) {
            let value = if how.starts_with(['[', '<']) || how.is_empty() { how } else { how.split(" | ").next().unwrap() };
            assert!(read(name, value).is_ok(), "{name} {value}");
        }
    }
    #[test]
    fn a_device_is_found_by_part_of_its_name() {
        let all = ["Kitchen", "Kitchen speaker", "Phone"];
        let find = |what| named(&all, what).map(|n| all[n]);
        assert_eq!(find("kitchen"), Ok("Kitchen"));
        assert_eq!(find("PHO"), Ok("Phone"));
        assert_eq!(find("speaker"), Ok("Kitchen speaker"));
        assert_eq!((find("kitch"), find("car")), (Err(true), Err(false)));
    }
    #[test]
    fn only_changes_are_told() {
        let at = |position_ms, time_ms| State { status: "playing", title: "A".into(), position_ms, time_ms, ..Default::default() };
        assert!(at(1000, 0).goes_on(&at(3100, 2000)));
        assert!(!at(1000, 0).goes_on(&at(60_000, 2000)), "somebody went ahead");
        let paused = |position_ms, time_ms| State { status: "paused", ..at(position_ms, time_ms) };
        assert!(paused(1000, 0).goes_on(&paused(1000, 90_000)));
        assert!(!at(1000, 0).goes_on(&paused(1000, 0)));
        assert!(!at(1000, 0).goes_on(&State { liked: true, ..at(1000, 0) }));
        assert_eq!(State::default().line(), "Nothing is playing");
        assert_eq!(State { artist: "B".into(), duration_ms: 90_000, ..at(61_000, 0) }.line(), "B - A [playing, 1:01 / 1:30]");
    }
}
