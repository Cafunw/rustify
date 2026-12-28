//! Passes on what is heard here to ListenBrainz and to Last.fm, each only once the listener has turned it on and
//! signed in. A play is written to a file first and leaves it when a service has taken it, so none is lost without
//! a connection or when the program closes.
use super::*;
use crate::i18n::tn;
use crate::library::{setting_row, settings_hit_any, settings_mark, toggle_in};
use rust_glass::context::HostCommand;
use rust_glass::geometry::smoothstep;
use rustify_core::scrobble::{self as wire, Accounts, Answer, Listen, Session, Stop, Token};
use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, future::Future, pin::Pin, sync::Mutex, time::Instant};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

/// How many plays wait at most. The oldest ones go first.
const MOST: usize = 5000;
/// After a try that failed, and at most after many of them.
const AGAIN: Duration = Duration::from_secs(20);
const RARELY: Duration = Duration::from_secs(1800);
/// How often Last.fm is asked whether the listener has said yes, and for how long.
const ASK: Duration = Duration::from_secs(3);
const PATIENCE: Duration = Duration::from_secs(600);
/// The button that takes back a sign-out.
pub const BACK: u64 = u64::MAX - 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Service {
    ListenBrainz,
    LastFm,
}
use Service::*;
const BOTH: [Service; 2] = [ListenBrainz, LastFm];
impl Service {
    fn name(self) -> &'static str {
        match self {
            ListenBrainz => "ListenBrainz",
            LastFm => "Last.fm",
        }
    }
    /// How many plays it takes at once.
    fn most(self) -> usize {
        match self {
            ListenBrainz => wire::LISTENBRAINZ_MOST,
            LastFm => wire::LASTFM_MOST,
        }
    }
}

/// A play that some service has not taken yet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Unsent {
    #[serde(flatten)]
    listen: Listen,
    to: Vec<Service>,
    /// Tells it from the others while the program runs.
    #[serde(skip)]
    id: u64,
}
/// They leave in the order in which they were heard.
#[derive(Default)]
struct Queue {
    all: VecDeque<Unsent>,
    last: u64,
    changed: bool,
}
impl Queue {
    /// A line that cannot be read must not take the others with it.
    fn read(text: &str) -> Self {
        let mut q = Self::default();
        text.lines().filter_map(|l| serde_json::from_str::<Unsent>(l).ok()).for_each(|u| q.add(u.listen, u.to));
        q.changed = false;
        q
    }
    fn write(&self) -> String {
        self.all.iter().filter_map(|u| serde_json::to_string(u).ok()).map(|l| l + "\n").collect()
    }
    fn add(&mut self, listen: Listen, to: Vec<Service>) {
        if to.is_empty() {
            return;
        }
        self.last += 1;
        self.all.push_back(Unsent { listen, to, id: self.last });
        while self.all.len() > MOST {
            self.all.pop_front();
        }
        self.changed = true
    }
    fn count(&self, s: Service) -> usize {
        self.all.iter().filter(|u| u.to.contains(&s)).count()
    }
    fn first(&self, s: Service, most: usize) -> Vec<&Unsent> {
        self.all.iter().filter(|u| u.to.contains(&s)).take(most).collect()
    }
    /// The service has them, or does not want them.
    fn done(&mut self, s: Service, ids: &[u64]) {
        for u in self.all.iter_mut().filter(|u| ids.contains(&u.id)) {
            u.to.retain(|t| *t != s)
        }
        self.all.retain(|u| !u.to.is_empty());
        self.changed = true
    }
    /// Takes out what waits for it, and returns that.
    fn forget(&mut self, s: Service) -> Vec<Listen> {
        let (ids, gone): (Vec<_>, Vec<_>) = self.first(s, MOST).into_iter().map(|u| (u.id, u.listen.clone())).unzip();
        self.done(s, &ids);
        gone
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trouble {
    /// What was typed is no key.
    Wrong,
    /// The service has thrown the login away.
    Refused,
    /// Nobody said yes in the browser.
    Over,
    /// No answer to a sign-in, and none to a play.
    NoSignIn,
    Away,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Out,
    Asking,
    /// Waits for a yes at this address.
    Browser(String),
    In(String),
}
/// What the settings show of a service.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub state: State,
    pub trouble: Option<Trouble>,
    pub waits: usize,
    /// The last song it took.
    pub sent: String,
}
enum Order {
    On([bool; 2]),
    Token(String),
    Keys(String, String),
    Stop(Service),
    Out(Service),
    Back,
    Retry(Service),
    Begun(Listen),
    Heard(Listen),
}

/// A sign-in on its way.
#[derive(Clone)]
enum Login {
    Token(String),
    Keys(String, String),
    Browser { key: String, secret: String, token: String, door: String, until: Instant },
}
/// The end of a request.
enum Done {
    Name(Result<Token, Stop>),
    Door(Result<(String, String), Stop>),
    Session(Result<Option<Session>, Stop>),
    Now(Answer),
    Sent(Vec<u64>, String, Answer),
}
type Work = Pin<Box<dyn Future<Output = Done> + Send>>;
struct Post {
    on: bool,
    trouble: Option<Trouble>,
    login: Option<Login>,
    /// The request that is on its way. The answer to another one comes too late.
    busy: Option<u64>,
    after: Instant,
    tries: u32,
    /// So many plays go one by one, to find the one that the service does not want.
    alone: usize,
    /// The song that plays, until it is over.
    now: Option<(Listen, Instant)>,
    sent: String,
}
/// Everything that talks to the services. It runs beside the window from the first time that one of them is on.
struct Office {
    home: Option<PathBuf>,
    roots: [String; 2],
    accounts: Accounts,
    queue: Queue,
    posts: [Post; 2],
    requests: u64,
    new_accounts: bool,
    gone: Option<(Service, Accounts, Vec<Listen>)>,
}
impl Office {
    async fn open(home: Option<PathBuf>, roots: [String; 2]) -> Self {
        let files = home.clone();
        let read = move || {
            let Some(dir) = files else { return Default::default() };
            let queue = user_data::read_settings(&dir.join("unsent-plays.jsonl")).map(|b| Queue::read(&String::from_utf8_lossy(&b)));
            (Accounts::load(&dir.join("scrobble.json")), queue.unwrap_or_default())
        };
        let (accounts, queue) = tokio::task::spawn_blocking(read).await.unwrap_or_default();
        let post = || Post { on: false, trouble: None, login: None, busy: None, after: Instant::now(), tries: 0, alone: 0, now: None, sent: String::new() };
        Self { home, roots, accounts, queue, posts: [post(), post()], requests: 0, new_accounts: false, gone: None }
    }
    fn name(&self, s: Service) -> Option<&str> {
        match s {
            ListenBrainz => self.accounts.listenbrainz.as_ref().map(|a| a.name.as_str()),
            LastFm => self.accounts.lastfm.as_ref().map(|a| a.name.as_str()),
        }
    }
    fn take(&mut self, order: Order) {
        let now = Instant::now();
        let mut sign_in = |s: Service, login| {
            let p = &mut self.posts[s as usize];
            (p.login, p.trouble, p.busy, p.after) = (Some(login), None, None, now)
        };
        match order {
            Order::On(on) => {
                for (p, on) in self.posts.iter_mut().zip(on) {
                    p.on = on;
                    if !on {
                        (p.now, p.login) = (None, None)
                    }
                }
            }
            Order::Token(t) => sign_in(ListenBrainz, Login::Token(t)),
            Order::Keys(key, secret) => sign_in(LastFm, Login::Keys(key, secret)),
            Order::Stop(s) => {
                let p = &mut self.posts[s as usize];
                (p.login, p.busy) = (None, None)
            }
            Order::Retry(s) => {
                let p = &mut self.posts[s as usize];
                (p.after, p.tries) = (now, 0)
            }
            Order::Out(s) => {
                let gone = match s {
                    ListenBrainz => Accounts { listenbrainz: self.accounts.listenbrainz.take(), ..Default::default() },
                    LastFm => Accounts { lastfm: self.accounts.lastfm.take(), ..Default::default() },
                };
                self.gone = Some((s, gone, self.queue.forget(s)));
                self.new_accounts = true;
                let p = &mut self.posts[s as usize];
                *p = Post { on: p.on, trouble: None, login: None, busy: None, after: now, tries: 0, alone: 0, now: None, sent: String::new() }
            }
            Order::Back => {
                let Some((s, gone, plays)) = self.gone.take() else { return };
                if self.name(s).is_none() {
                    match s {
                        ListenBrainz => self.accounts.listenbrainz = gone.listenbrainz,
                        LastFm => self.accounts.lastfm = gone.lastfm,
                    }
                    self.posts[s as usize].login = None;
                    plays.into_iter().for_each(|l| self.queue.add(l, vec![s]));
                    self.new_accounts = true
                }
            }
            Order::Begun(l) => {
                let until = now + Duration::from_millis(if l.ms == 0 { 240_000 } else { l.ms });
                for s in BOTH {
                    if self.posts[s as usize].on && self.name(s).is_some() {
                        self.posts[s as usize].now = Some((l.clone(), until))
                    }
                }
            }
            Order::Heard(l) => {
                let to: Vec<_> = BOTH.into_iter().filter(|s| self.posts[*s as usize].on && self.name(*s).is_some()).collect();
                for s in &to {
                    // The connection may be back.
                    let p = &mut self.posts[*s as usize];
                    p.after = p.after.min(now + ASK)
                }
                self.queue.add(l, to)
            }
        }
    }
    /// What there is to do for a service now, with the number of the request.
    fn next(&mut self, s: Service) -> Option<(u64, Work)> {
        let now = Instant::now();
        let p = &mut self.posts[s as usize];
        if p.busy.is_some() || !p.on || now < p.after {
            return None;
        }
        if matches!(&p.login, Some(Login::Browser { until, .. }) if now > *until) {
            (p.login, p.trouble) = (None, Some(Trouble::Over))
        }
        p.now = p.now.take().filter(|n| n.1 > now);
        let root = self.roots[s as usize].clone();
        let work: Work = if let Some(login) = p.login.clone() {
            Box::pin(async move {
                let c = wire::client();
                match login {
                    Login::Token(token) => Done::Name(wire::listenbrainz_name(&c, &root, &token).await.map(|name| Token { name, token })),
                    Login::Keys(key, secret) => Done::Door(wire::lastfm_token(&c, &root, &key, &secret).await),
                    Login::Browser { key, secret, token, .. } => Done::Session(wire::lastfm_session(&c, &root, &key, &secret, &token).await),
                }
            })
        } else {
            if p.trouble == Some(Trouble::Refused) {
                return None;
            }
            let a = self.accounts.clone();
            let send = move |plays: Vec<Listen>, now: bool| async move {
                let c = wire::client();
                match (s, a.listenbrainz, a.lastfm) {
                    (ListenBrainz, Some(a), _) => wire::listenbrainz(&c, &root, &a.token, &plays, now).await,
                    (LastFm, _, Some(a)) => wire::lastfm(&c, &root, &a, &plays, now).await,
                    _ => Answer::SignIn,
                }
            };
            self.accounts_have(s).then_some(())?;
            let p = &mut self.posts[s as usize];
            if let Some((song, _)) = p.now.take() {
                Box::pin(async move { Done::Now(send(vec![song], true).await) })
            } else {
                let plays = self.queue.first(s, if p.alone > 0 { 1 } else { s.most() });
                let title = plays.last()?.listen.title.clone();
                let (ids, plays) = plays.into_iter().map(|u| (u.id, u.listen.clone())).unzip();
                Box::pin(async move { Done::Sent(ids, title, send(plays, false).await) })
            }
        };
        self.requests += 1;
        self.posts[s as usize].busy = Some(self.requests);
        Some((self.requests, work))
    }
    fn accounts_have(&self, s: Service) -> bool {
        self.name(s).is_some()
    }
    fn done(&mut self, s: Service, request: u64, done: Done) {
        let now = Instant::now();
        let p = &mut self.posts[s as usize];
        if p.busy != Some(request) {
            return;
        }
        p.busy = None;
        let why = |stop| match stop {
            Stop::Refused => Trouble::Wrong,
            Stop::Over => Trouble::Over,
            Stop::Later => Trouble::NoSignIn,
        };
        let mut entered = None;
        match done {
            Done::Name(Ok(a)) => entered = Some(Accounts { listenbrainz: Some(a), ..Default::default() }),
            Done::Door(Ok((token, door))) => {
                if let Some(Login::Keys(key, secret)) = p.login.take() {
                    p.login = Some(Login::Browser { key, secret, token, door, until: now + PATIENCE });
                    p.after = now + ASK
                }
            }
            Done::Session(Ok(Some(a))) => entered = Some(Accounts { lastfm: Some(a), ..Default::default() }),
            // Without a connection the yes in the browser is still worth waiting for.
            Done::Session(Ok(None) | Err(Stop::Later)) => p.after = now + ASK,
            Done::Name(Err(stop)) | Done::Door(Err(stop)) | Done::Session(Err(stop)) => (p.login, p.trouble) = (None, Some(why(stop))),
            Done::Now(answer) => self.said(s, answer),
            Done::Sent(ids, title, answer) => {
                match answer {
                    Answer::Taken => {
                        self.queue.done(s, &ids);
                        (p.sent, p.alone) = (title, p.alone.saturating_sub(1))
                    }
                    Answer::Never if ids.len() > 1 => p.alone = ids.len(),
                    Answer::Never => {
                        self.queue.done(s, &ids);
                        p.alone = p.alone.saturating_sub(1)
                    }
                    _ => (),
                }
                self.said(s, answer)
            }
        }
        let Some(new) = entered else { return };
        let p = &mut self.posts[s as usize];
        (p.login, p.trouble, p.tries, p.after) = (None, None, 0, now);
        // What waits was heard by somebody else.
        let old = self.name(s).map(str::to_owned);
        match s {
            ListenBrainz => self.accounts.listenbrainz = new.listenbrainz,
            LastFm => self.accounts.lastfm = new.lastfm,
        }
        if old.is_some() && old.as_deref() != self.name(s) {
            self.queue.forget(s);
        }
        self.new_accounts = true
    }
    /// What the answer means for the next request.
    fn said(&mut self, s: Service, answer: Answer) {
        let (p, now) = (&mut self.posts[s as usize], Instant::now());
        match answer {
            Answer::Taken | Answer::Never => (p.trouble, p.tries, p.after) = (None, 0, now + Duration::from_millis(500)),
            Answer::SignIn => p.trouble = Some(Trouble::Refused),
            Answer::Later(wait) => {
                p.trouble = Some(Trouble::Away);
                p.after = now + wait.unwrap_or_else(|| (AGAIN * 2u32.pow(p.tries.min(10))).min(RARELY)).min(RARELY);
                p.tries += 1
            }
        }
    }
    /// When something has to be done without an order.
    fn wake(&self) -> Option<Instant> {
        let waits = |s: &Service| {
            let p = &self.posts[*s as usize];
            let plays = self.name(*s).is_some() && p.trouble != Some(Trouble::Refused) && (p.now.is_some() || self.queue.count(*s) > 0);
            p.on && p.busy.is_none() && (p.login.is_some() || plays)
        };
        BOTH.into_iter().filter(waits).map(|s| self.posts[s as usize].after).min()
    }
    fn lines(&self) -> [Line; 2] {
        BOTH.map(|s| {
            let p = &self.posts[s as usize];
            let state = match (&p.login, self.name(s)) {
                (Some(Login::Browser { door, .. }), _) => State::Browser(door.clone()),
                (Some(_), _) => State::Asking,
                (None, Some(name)) => State::In(name.into()),
                (None, None) => State::Out,
            };
            Line { state, trouble: p.trouble, waits: self.queue.count(s), sent: p.sent.clone() }
        })
    }
    /// Writes down what has changed. What could not be written is tried again with the next change.
    async fn keep(&mut self) {
        let Some(home) = self.home.clone() else { return };
        let accounts = self.new_accounts.then(|| self.accounts.clone());
        let queue = self.queue.changed.then(|| self.queue.write());
        if accounts.is_none() && queue.is_none() {
            return;
        }
        let write = move || {
            let file = home.join("unsent-plays.jsonl");
            let queued = queue.is_none_or(|text| match text.is_empty() {
                true => std::fs::remove_file(&file).is_ok() || !file.exists(),
                false => user_data::write_settings(&file, text.as_bytes()).is_ok(),
            });
            (accounts.is_none_or(|a| a.save(&home.join("scrobble.json")).is_ok()), queued)
        };
        let (accounts, queue) = tokio::task::spawn_blocking(write).await.unwrap_or_default();
        self.new_accounts &= !accounts;
        self.queue.changed &= !queue
    }
}
fn show(lines: &Mutex<[Line; 2]>, new: [Line; 2]) {
    let mut old = lines.lock().unwrap_or_else(|e| e.into_inner());
    if *old != new {
        *old = new;
        tray::wake()
    }
}
async fn work(mut orders: UnboundedReceiver<Order>, lines: Arc<Mutex<[Line; 2]>>, home: Option<PathBuf>, roots: [String; 2]) {
    let mut office = Office::open(home, roots).await;
    let mut out = tokio::task::JoinSet::new();
    loop {
        for s in BOTH {
            if let Some((request, work)) = office.next(s) {
                out.spawn(async move { (s, request, work.await) });
            }
        }
        show(&lines, office.lines());
        let wake = office.wake();
        tokio::select! {
            order = orders.recv() => match order {
                Some(order) => office.take(order),
                None => return,
            },
            Some(Ok((s, request, done))) = out.join_next() => office.done(s, request, done),
            _ = tokio::time::sleep(wake.map_or(Duration::ZERO, |w| w.saturating_duration_since(Instant::now()))), if wake.is_some() => (),
        }
        office.keep().await
    }
}

/// The two services as the window sees them.
pub struct Scrobbler {
    line: Option<UnboundedSender<Order>>,
    lines: Arc<Mutex<[Line; 2]>>,
    on: [bool; 2],
    /// Where the keys and the unsent plays are, and who is asked. Tests have their own.
    pub home: Option<PathBuf>,
    pub roots: [String; 2],
    token: String,
    key: String,
    secret: String,
    /// The address that was opened in the browser, and the refusals that were told.
    opened: String,
    told: [bool; 2],
}
impl Default for Scrobbler {
    fn default() -> Self {
        #[cfg(feature = "lab")]
        let test = cfg!(test) || lab::fixture::active();
        #[cfg(not(feature = "lab"))]
        let test = cfg!(test);
        let nobody = "http://127.0.0.1:1";
        Self {
            line: None,
            lines: Default::default(),
            on: [false; 2],
            home: (!test).then(user_data::data_dir),
            roots: if test { [nobody; 2] } else { [wire::LISTENBRAINZ, wire::LASTFM] }.map(str::to_owned),
            token: String::new(),
            key: String::new(),
            secret: String::new(),
            opened: String::new(),
            told: [false; 2],
        }
    }
}
impl Scrobbler {
    /// Begins with the first service that is on. Later ones only turn their own post on and off.
    fn follow(&mut self, on: [bool; 2]) {
        if self.on == on {
            return;
        }
        self.on = on;
        if self.line.is_none() {
            let (line, orders) = unbounded_channel();
            tokio::spawn(work(orders, self.lines.clone(), self.home.clone(), self.roots.clone()));
            self.line = Some(line)
        }
        self.ask(Order::On(on))
    }
    fn ask(&self, order: Order) {
        if let Some(line) = &self.line {
            let _ = line.send(order);
        }
    }
    pub fn lines(&self) -> [Line; 2] {
        self.lines.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}
/// What the services want to know. Without an artist it is no song to them.
fn listen(p: &stats::Piece) -> Option<Listen> {
    let artists: Vec<String> = p.by.iter().map(|a| a.1.trim().to_owned()).filter(|n| !n.is_empty()).collect();
    if artists.is_empty() || p.title.trim().is_empty() {
        return None;
    }
    let link = p.uri.strip_prefix("spotify:track:").map(|id| format!("https://open.spotify.com/track/{id}"));
    Some(Listen { at: p.at, title: p.title.clone(), artists, album: p.album.1.clone(), ms: p.len, link: link.unwrap_or_default() })
}

const TOKEN_PAGE: &str = "https://listenbrainz.org/settings/";
const KEY_PAGE: &str = "https://www.last.fm/api/account/create";
const APPS_PAGE: &str = "https://www.last.fm/settings/applications";

impl Desk {
    fn scrobbles(&self) -> [bool; 2] {
        [self.extra.listenbrainz, self.extra.lastfm]
    }
    /// Passes on what was heard since the last look, also while the window is away.
    pub fn send_plays(&mut self) {
        let (begun, through) = (self.v.meter.begun.take(), self.v.meter.through.take());
        let on = self.scrobbles();
        self.v.scrobble.follow(on);
        if on == [false; 2] {
            return;
        }
        if let Some(l) = through.as_ref().and_then(listen) {
            self.v.scrobble.ask(Order::Heard(l))
        }
        if let Some(l) = begun.as_ref().and_then(listen) {
            self.v.scrobble.ask(Order::Begun(l))
        }
    }
    /// Opens the page where the listener says yes, and tells when a service has thrown the login away.
    pub fn scrobble_tick(&mut self, ctx: &mut Context) {
        if self.scrobbles() == [false; 2] {
            return;
        }
        let lines = self.v.scrobble.lines();
        for (s, l) in BOTH.into_iter().zip(lines) {
            if let State::Browser(door) = &l.state {
                if self.v.scrobble.opened != *door {
                    self.v.scrobble.opened = door.clone();
                    ctx.host_commands.push(HostCommand::OpenUrl(door.clone()))
                }
            }
            let refused = l.trouble == Some(Trouble::Refused);
            if refused && !std::mem::replace(&mut self.v.scrobble.told[s as usize], refused) {
                ctx.toast(Some(Icon::Warning), tf("{service} no longer accepts your sign-in. Your plays wait here.", &[("service", s.name())]))
            }
            self.v.scrobble.told[s as usize] = refused
        }
    }
    pub fn signed_in_again(&mut self) {
        self.v.scrobble.ask(Order::Back)
    }

    pub fn scrobble_settings(&mut self, ui: &mut Ui, q: &str) {
        for s in BOTH {
            let label = match s {
                ListenBrainz => "Send plays to ListenBrainz",
                LastFm => "Send plays to Last.fm",
            };
            if !settings_hit_any(q, &[label, "Scrobbling", "scrobble", "ListenBrainz", "Last.fm", "lastfm"]) {
                continue;
            }
            if !q.is_empty() {
                settings_mark()
            }
            let on = self.scrobbles()[s as usize];
            let a = setting_row(ui, tr(label), 52.);
            if toggle_in(ui, a, tr(label), on) {
                match s {
                    ListenBrainz => self.extra.listenbrainz ^= true,
                    LastFm => self.extra.lastfm ^= true,
                }
                self.save()
            }
            unrolled(ui, ("scrobble", s), on, |ui| self.service(ui, s));
        }
        if q.is_empty() {
            para(ui, tr("Tells these services what you hear on this computer: title, artist and album of every song that played for half its length or for four minutes. Podcasts stay out. Without a connection the plays wait here."))
        }
    }
    /// The sign-in of a service, or who is signed in.
    fn service(&mut self, ui: &mut Ui, s: Service) {
        let line = self.v.scrobble.lines()[s as usize].clone();
        let form = matches!(line.state, State::Out) || line.trouble == Some(Trouble::Refused) && matches!(line.state, State::In(_));
        let kind = match &line.state {
            _ if form => 0u8,
            State::Asking => 1,
            State::Browser(_) => 2,
            _ => 3,
        };
        // One state goes over into the next.
        let id = ui.make_id(("scrobble-state", s));
        let now = ui.ctx.time;
        let since = match ui.ctx.try_get::<(u8, f64)>(id) {
            Some((k, at)) if k == kind => at,
            before => {
                let at = if before.is_some() && !ui.ctx.theme.reduce_motion { now } else { -9. };
                ui.ctx.set(id, (kind, at));
                at
            }
        };
        let t = ((now - since) / motion::secs(Move::Panel, 0.24)).clamp(0., 1.) as f32;
        if t < 1. {
            ui.ctx.request_repaint()
        }
        let opacity = ui.opacity;
        ui.opacity *= smoothstep(0., 1., t);
        match kind {
            0 => self.sign_in(ui, s, &line),
            1 => {
                let text = tf("Signing in to {service}…", &[("service", s.name())]);
                if waits(ui, ("scrobble-asks", s), &text, &[tr("Cancel")]).is_some() {
                    self.v.scrobble.ask(Order::Stop(s))
                }
            }
            2 => match waits(ui, ("scrobble-browser", s), tr("Allow access in your browser. Rustify notices it by itself."), &[tr("Open again"), tr("Cancel")]) {
                Some(0) => {
                    if let State::Browser(door) = line.state {
                        ui.ctx.host_commands.push(HostCommand::OpenUrl(door))
                    }
                }
                Some(_) => self.v.scrobble.ask(Order::Stop(s)),
                None => (),
            },
            _ => self.signed_in(ui, s, &line),
        }
        ui.opacity = opacity
    }
    fn sign_in(&mut self, ui: &mut Ui, s: Service, line: &Line) {
        let mut focused = false;
        let mut field = |ui: &mut Ui, key: &str, a: Rect, edit: TextEdit, name: &str| {
            let r = ui.in_rect(key, a, |ui| ui.add(edit.width(a.width()).hint(name)));
            ui.ctx.access_label(r.id, name);
            focused |= r.focused
        };
        let v = &mut self.v.scrobble;
        let a = row(ui, 36.);
        let (ready, link, page) = match s {
            ListenBrainz => {
                field(ui, "scrobble-token", a, TextEdit::new(&mut v.token).password(), tr("User token"));
                (!v.token.trim().is_empty(), tr("Get your token"), TOKEN_PAGE)
            }
            LastFm => {
                let half = (a.width() - 8.) * 0.5;
                field(ui, "scrobble-key", sub(a, 0., 0., half, 36.), TextEdit::new(&mut v.key), tr("API key"));
                field(ui, "scrobble-secret", sub(a, half + 8., 0., half, 36.), TextEdit::new(&mut v.secret).password(), tr("Shared secret"));
                (!v.key.trim().is_empty() && !v.secret.trim().is_empty(), tr("Get an API key"), KEY_PAGE)
            }
        };
        // Enter leaves the field in the same frame.
        let typing = ui.ctx.try_get::<bool>(Id::new(("scrobble-typing", s))).unwrap_or(false);
        ui.ctx.set(Id::new(("scrobble-typing", s)), focused);
        self.v.editing |= focused;
        let entered = (typing || focused) && ready && ui.ctx.input.take_key(Key::Enter);
        let a = row(ui, 36.);
        let w = button_width(ui, tr("Sign in"), 14., 40., 92.).min(a.width() * 0.5);
        if link_text_ex(ui, ("scrobble-page", s), sub(a, 2., 0., a.width() - w - 14., 36.), link, 14., Weight::Semibold, text_color()).0 {
            ui.ctx.host_commands.push(HostCommand::OpenUrl(page.into()))
        }
        let pressed = ui.add_enabled(ready, |ui| pill(ui, ("scrobble-in", s), sub(a, a.width() - w, 0., w, 36.), tr("Sign in"), None, false));
        // Two services may ask at once.
        named(ui, ("scrobble-in", s), &tf("Sign in to {service}", &[("service", s.name())]));
        if pressed || entered {
            let take = |s: &mut String| std::mem::take(s).trim().to_owned();
            let v = &mut self.v.scrobble;
            let order = match s {
                ListenBrainz => Order::Token(take(&mut v.token)),
                LastFm => Order::Keys(take(&mut v.key), take(&mut v.secret)),
            };
            v.ask(order)
        }
        let name = [("service", s.name())];
        let said = match line.trouble {
            Some(Trouble::Wrong) if s == LastFm => tr("Last.fm does not know this key, or the secret does not belong to it.").into(),
            Some(Trouble::Wrong) => tf("{service} does not know this token.", &name),
            Some(Trouble::Refused) => {
                let n = line.waits as u64;
                let waits = if n == 0 { String::new() } else { format!(" {}", tn("{count} play waits.", "{count} plays wait.", n)) };
                tf("{service} no longer accepts your sign-in. Sign in again.", &name) + &waits
            }
            Some(Trouble::Over) => tr("Access was not allowed in the browser. Try it again.").into(),
            Some(_) => tf("{service} could not be reached. Try it again.", &name),
            None if s == LastFm => tr("Last.fm needs an API key of your own for this. Name it as you like, and leave the callback URL empty.").into(),
            None => String::new(),
        };
        para(ui, &said)
    }
    fn signed_in(&mut self, ui: &mut Ui, s: Service, line: &Line) {
        let State::In(name) = &line.state else { return };
        let a = row(ui, 60.);
        let theme = css::active();
        ui.painter().fill(a, 13., theme.surface_bg.unwrap_or_else(|| Color::white(0.044)).fade(theme.surface_opacity.unwrap_or(1.)));
        let id = ui.make_id(("scrobble-in", s));
        let well = ui.ctx.animate_bool(id, line.trouble.is_none(), motion::tune(Move::Panel, Tuning::SMOOTH)).clamp(0., 1.);
        let dot = Rect::from_center_size(vec2(a.left() + 21., a.top() + 21.), Vec2::splat(9.));
        ui.painter().fill(dot, Corner::Capsule, muted_color().lerp(accent_color(), well));
        let out = tr("Sign out");
        let w = button_width(ui, out, 14., 34., 84.).min(a.width() * 0.4);
        let room = a.width() - w - 14. - 36. - 12.;
        text(ui, sub(a, 36., 10., room, 22.), &tf("Signed in as {name}", &[("name", name)]), 15., Weight::Medium, text_color());
        let below = sub(a, 36., 31., room, 19.);
        let (n, away) = (line.waits as u64, line.trouble.is_some());
        let said = match (n, away) {
            (0, _) if line.sent.is_empty() => tr("Ready for the next song").into(),
            (0, _) => tf("Last sent: {song}", &[("song", &line.sent)]),
            (_, false) => tn("Sending {count} play…", "Sending {count} plays…", n),
            _ => tn("{count} play waits for a connection", "{count} plays wait for a connection", n),
        };
        if n > 0 && away {
            // The words come first, and what is left is for the button.
            let again = tr("Try again");
            let w = ui.ctx.measure(again, 13., Weight::Semibold).x.ceil() + 1.;
            let words = ui.ctx.measure(&said, 13., Weight::Regular).x.ceil().min((room - w - 10.).max(0.)) + 1.;
            text(ui, Rect { max: vec2(below.left() + words, below.bottom()), ..below }, &said, 13., Weight::Regular, muted_color());
            if link_text_ex(ui, ("scrobble-again", s), sub(below, words + 9., 0., w, 19.), again, 13., Weight::Semibold, text_color()).0 {
                self.v.scrobble.ask(Order::Retry(s))
            }
            named(ui, ("scrobble-again", s), &format!("{again}, {}", s.name()))
        } else {
            text(ui, below, &said, 13., Weight::Regular, muted_color())
        }
        let pressed = outline(ui, ("scrobble-out", s), sub(a, a.width() - w - 14., 13., w, 34.), out);
        named(ui, ("scrobble-out", s), &tf("Sign out of {service}", &[("service", s.name())]));
        if pressed {
            self.v.scrobble.ask(Order::Out(s));
            ui.ctx.close_toast(BACK);
            ui.ctx.toast_action(Some(Icon::Check), tf("Signed out of {service}", &[("service", s.name())]), tr("Undo"), BACK)
        }
        if s == LastFm {
            para(ui, tr("If your Spotify account is linked with Last.fm too, your songs count twice. Keep only one of the two."));
            let a = row(ui, 22.);
            if link_text_ex(ui, "scrobble-apps", sub(a, 2., 0., a.width() - 2., 22.), tr("See what is linked with Last.fm"), 14., Weight::Semibold, text_color()).0 {
                ui.ctx.host_commands.push(HostCommand::OpenUrl(APPS_PAGE.into()))
            }
        }
    }
}
/// The whole name of a button for those who hear it.
fn named(ui: &mut Ui, key: impl std::hash::Hash, name: &str) {
    let id = ui.make_id(key);
    ui.ctx.access_label(id, name)
}
/// Something that is being waited for, with buttons below. Returns the one that was pressed.
fn waits(ui: &mut Ui, key: impl std::hash::Hash, words: &str, all: &[&str]) -> Option<usize> {
    let id = ui.make_id(key);
    let l = clamp(ui, words, 14., Weight::Regular, ui.available_width() - 36., 3);
    let a = row(ui, l.size.y.max(22.) + 8.);
    sized_spinner(ui, vec2(a.left() + 14., a.center().y), 0.8, 9.);
    ui.painter().text(vec2(a.left() + 34., (a.center().y - l.size.y * 0.5).round()), &l, text_color());
    let widths: Vec<f32> = all.iter().map(|s| button_width(ui, s, 14., 34., 84.).min(ui.available_width())).collect();
    let at = flow(&widths, 8., ui.available_width());
    let a = row(ui, 34. + 42. * at.last().map_or(0, |p| p.1) as f32);
    let pressed = |n: &usize| outline(ui, id.with(*n), sub(a, at[*n].0, at[*n].1 as f32 * 42., widths[*n], 34.), all[*n]);
    (0..all.len()).filter(pressed).last()
}
/// Lines that come out of the one above and go back into it. What comes after them makes room at the same pace.
fn unrolled(ui: &mut Ui, key: impl std::hash::Hash, open: bool, f: impl FnOnce(&mut Ui)) {
    let id = ui.make_id(key);
    let t = ui.ctx.animate_bool(id, open, motion::tune(Move::Panel, Tuning::new(0.26, 1.))).clamp(0., 1.);
    if t < 0.004 {
        return;
    }
    let (room, gap) = (id.with("room"), ui.spacing);
    let known = ui.ctx.try_get::<f32>(room);
    let tall = match known {
        // It grows and shrinks with what it says.
        Some(h) => ui.ctx.animate(id.with("tall"), h, motion::tune(Move::Panel, Tuning::new(0.24, 1.))),
        None => 0.,
    };
    ui.space(-gap * (1. - t));
    let a = row(ui, (tall * t).max(0.));
    let (clip, opacity) = (ui.clip, ui.opacity);
    // Fields have a ring around them once they have the keyboard.
    let edge = 5. * t;
    ui.clip = clip.intersect(Rect { min: a.min - vec2(8., edge), max: a.max + vec2(8., edge) });
    ui.opacity *= smoothstep(0.1, 1., t);
    let ((), size) = ui.in_rect_sized(id, rect(a.left(), a.top(), a.width(), 2000.), |ui| if open { f(ui) } else { ui.add_enabled(false, f) });
    (ui.clip, ui.opacity) = (clip, opacity);
    if known != Some(size.y) {
        ui.ctx.set(room, size.y);
        // The page never shows without the room that they need.
        if known.is_none() { ui.ctx.request_relayout() } else { ui.ctx.request_repaint() }
    }
}

/// Both services on this computer, as far as they matter here. They know one listener, with made-up keys.
#[cfg(test)]
pub mod fake {
    use std::io::{Read, Write};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    pub struct Seen {
        /// No answer of any use.
        pub down: bool,
        /// The listener has said yes in the browser.
        pub yes: bool,
        /// The logins no longer count.
        pub thrown_out: bool,
        /// The titles of the plays, and of the songs that were said to play now.
        pub plays: [Vec<String>; 2],
        pub now: [Vec<String>; 2],
        pub requests: usize,
    }
    pub const TOKEN: &str = "made-up-token";
    pub const KEY: &str = "made-up-key";
    pub const SECRET: &str = "made-up-secret";

    fn answer(seen: &Mutex<Seen>, head: &str, body: &str) -> (u16, String) {
        let mut seen = seen.lock().unwrap();
        seen.requests += 1;
        if seen.down {
            return (503, "<html>".into());
        }
        if head.starts_with("GET /1/validate-token") {
            let valid = head.contains(&format!("Token {TOKEN}\r\n"));
            return (200, format!(r#"{{"valid":{valid},"user_name":"listener"}}"#));
        }
        if head.starts_with("POST /1/submit-listens") {
            if seen.thrown_out {
                return (401, "{}".into());
            }
            let all: serde_json::Value = serde_json::from_str(body).unwrap();
            let titles = || all["payload"].as_array().unwrap().iter().map(|p| p["track_metadata"]["track_name"].as_str().unwrap().to_owned());
            if titles().any(|t| t == "Unwanted") {
                return (400, "{}".into());
            }
            let now = all["listen_type"] == "playing_now";
            if now { seen.now[0].extend(titles()) } else { seen.plays[0].extend(titles()) }
            return (200, r#"{"status":"ok"}"#.into());
        }
        let fields: Vec<(String, String)> = reqwest::Url::parse(&format!("http://form/?{body}")).unwrap().query_pairs().into_owned().collect();
        let of = |name: &str| fields.iter().find(|f| f.0 == name).map_or("", |f| f.1.as_str());
        let error = |n: u32| (403, format!(r#"{{"error":{n},"message":""}}"#));
        if of("api_key") != KEY {
            return error(10);
        }
        match of("method") {
            "auth.getToken" => (200, r#"{"token":"made-up-door"}"#.into()),
            "auth.getSession" if !seen.yes => error(14),
            "auth.getSession" => (200, r#"{"session":{"name":"listener_fm","key":"made-up-session"}}"#.into()),
            _ if seen.thrown_out || of("sk") != "made-up-session" => error(9),
            "track.updateNowPlaying" => {
                seen.now[1].push(of("track").into());
                (200, "{}".into())
            }
            _ => {
                let titles: Vec<String> = fields.iter().filter(|f| f.0.starts_with("track[")).map(|f| f.1.clone()).collect();
                seen.plays[1].extend(titles);
                (200, "{}".into())
            }
        }
    }
    /// Starts them. They go with the test.
    pub fn start() -> (String, Arc<Mutex<Seen>>) {
        let door = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let root = format!("http://{}", door.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Seen::default()));
        let theirs = seen.clone();
        std::thread::spawn(move || {
            for guest in door.incoming() {
                let (Ok(mut guest), theirs) = (guest, theirs.clone()) else { continue };
                std::thread::spawn(move || {
                    let (mut all, mut part) = (Vec::new(), [0; 4096]);
                    while let Ok(n @ 1..) = guest.read(&mut part) {
                        all.extend_from_slice(&part[..n]);
                        let text = String::from_utf8_lossy(&all).into_owned();
                        let Some(end) = text.find("\r\n\r\n") else { continue };
                        let (head, body) = (&text[..end + 2], &text[end + 4..]);
                        let long = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length: ")?.parse().ok()).unwrap_or(0);
                        if body.len() < long {
                            continue;
                        }
                        let (status, said) = answer(&theirs, head, body);
                        let _ = write!(guest, "HTTP/1.1 {status} x\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{said}", said.len());
                        return;
                    }
                });
            }
        });
        (root, seen)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(n: u64) -> Listen {
        Listen { at: 1_800_000_000 + n, title: format!("Song {n}"), artists: vec!["Ada Bell".into()], ms: 180_000, ..Default::default() }
    }
    #[test]
    fn plays_leave_the_queue_when_all_have_them() {
        let mut q = Queue::default();
        q.add(song(0), vec![]);
        (1..=3).for_each(|n| q.add(song(n), if n == 2 { vec![LastFm] } else { BOTH.to_vec() }));
        assert_eq!((q.count(ListenBrainz), q.count(LastFm)), (2, 3));
        let ids = |q: &Queue, s, most| q.first(s, most).iter().map(|u| u.id).collect::<Vec<_>>();
        let first = ids(&q, LastFm, 2);
        q.done(LastFm, &first);
        assert_eq!((q.count(ListenBrainz), q.count(LastFm), q.all.len()), (2, 1, 2));
        // The file, with a line that a crash has cut off.
        let text = q.write() + "{\"at\":18";
        let again = Queue::read(&text);
        assert_eq!(again.all.iter().map(|u| (&u.listen, &u.to)).collect::<Vec<_>>(), q.all.iter().map(|u| (&u.listen, &u.to)).collect::<Vec<_>>());
        assert!(!again.changed && ids(&again, ListenBrainz, 9) == [1, 2]);
        assert_eq!(q.forget(ListenBrainz), [song(1), song(3)]);
        assert_eq!((q.count(ListenBrainz), q.all.len()), (0, 1));
        (0..MOST as u64 + 5).for_each(|n| q.add(song(n), vec![LastFm]));
        assert_eq!((q.all.len(), &q.all[0].listen), (MOST, &song(5)));
    }
    #[test]
    fn only_songs_with_a_name_and_an_artist_are_passed_on() {
        let p = stats::Piece { at: 7, uri: "spotify:track:abc".into(), title: "Song".into(), by: vec![("".into(), "Ada Bell".into()), ("".into(), " ".into())], len: 9, ..Default::default() };
        let l = listen(&p).unwrap();
        assert_eq!((l.link.as_str(), l.artists.len(), l.at), ("https://open.spotify.com/track/abc", 1, 7));
        assert_eq!(listen(&stats::Piece { uri: "spotify:local:x".into(), ..p.clone() }).unwrap().link, "");
        assert!(listen(&stats::Piece { by: vec![], ..p.clone() }).is_none() && listen(&stats::Piece { title: " ".into(), ..p }).is_none());
    }
    /// Waits for something that the services or the lines show.
    async fn until(what: &str, mut is: impl FnMut() -> bool) {
        for _ in 0..1500 {
            if is() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await
        }
        panic!("{what}")
    }
    #[tokio::test(flavor = "multi_thread")]
    async fn plays_reach_both_services_and_none_is_lost() {
        let home = std::env::temp_dir().join(format!("rustify-scrobbler-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let (root, seen) = fake::start();
        // A Mac asks the person at it before a test may have the key for the file.
        let kept = cfg!(not(target_os = "macos"));
        let new = || Scrobbler { home: kept.then(|| home.clone()), roots: [root.clone(), root.clone()], ..Default::default() };
        let mut s = new();
        let state = |s: &Scrobbler, n: Service| s.lines()[n as usize].clone();
        s.follow([true, true]);
        s.ask(Order::Heard(song(0)));
        s.ask(Order::Token("wrong".into()));
        until("a wrong token", || state(&s, ListenBrainz).trouble == Some(Trouble::Wrong)).await;
        assert_eq!((state(&s, ListenBrainz).state, state(&s, ListenBrainz).waits), (State::Out, 0), "nothing is kept for a service without a login");
        s.ask(Order::Token(fake::TOKEN.into()));
        until("signed in", || state(&s, ListenBrainz).state == State::In("listener".into())).await;
        s.ask(Order::Keys("wrong".into(), fake::SECRET.into()));
        until("a wrong key", || state(&s, LastFm).trouble == Some(Trouble::Wrong)).await;
        s.ask(Order::Keys(fake::KEY.into(), fake::SECRET.into()));
        until("the browser", || matches!(state(&s, LastFm).state, State::Browser(d) if d.ends_with("api_key=made-up-key&token=made-up-door"))).await;
        seen.lock().unwrap().yes = true;
        until("the other one too", || state(&s, LastFm).state == State::In("listener_fm".into())).await;
        s.ask(Order::Begun(song(1)));
        until("the song that plays", || seen.lock().unwrap().now.iter().all(|n| *n == ["Song 1"])).await;
        s.ask(Order::Heard(song(1)));
        until("the first play", || seen.lock().unwrap().plays.iter().all(|p| *p == ["Song 1"])).await;
        until("said so", || s.lines().iter().all(|l| l.waits == 0 && l.sent == "Song 1")).await;

        // No connection, and the program closes meanwhile.
        seen.lock().unwrap().down = true;
        s.ask(Order::Heard(Listen { title: "Unwanted".into(), ..song(2) }));
        s.ask(Order::Heard(song(3)));
        until("they wait", || s.lines().iter().all(|l| l.waits == 2 && l.trouble == Some(Trouble::Away))).await;
        if kept {
            let file = home.join("unsent-plays.jsonl");
            until("written down", || std::fs::read_to_string(&file).is_ok_and(|t| t.lines().count() == 2)).await;
            s = new();
            s.follow([true, true]);
            until("as before", || s.lines().iter().all(|l| l.waits == 2 && l.trouble == Some(Trouble::Away))).await;
        }
        seen.lock().unwrap().down = false;
        BOTH.into_iter().for_each(|n| s.ask(Order::Retry(n)));
        until("one is not wanted, and the others arrive", || {
            let seen = seen.lock().unwrap();
            seen.plays[0] == ["Song 1", "Song 3"] && seen.plays[1] == ["Song 1", "Unwanted", "Song 3"]
        })
        .await;

        // Off means that nothing is asked and nothing is kept.
        s.follow([false, true]);
        s.ask(Order::Heard(song(4)));
        until("only one", || seen.lock().unwrap().plays[1].len() == 4).await;
        assert_eq!(seen.lock().unwrap().plays[0].len(), 2);
        s.follow([true, true]);
        seen.lock().unwrap().thrown_out = true;
        s.ask(Order::Heard(song(5)));
        until("thrown out", || s.lines().iter().all(|l| l.trouble == Some(Trouble::Refused) && l.waits == 1)).await;
        let asked = seen.lock().unwrap().requests;
        s.ask(Order::Heard(song(6)));
        until("kept for later", || s.lines().iter().all(|l| l.waits == 2)).await;
        assert_eq!(seen.lock().unwrap().requests, asked, "no knocking");
        seen.lock().unwrap().thrown_out = false;
        s.ask(Order::Token(fake::TOKEN.into()));
        until("in again, with what waited", || seen.lock().unwrap().plays[0].ends_with(&["Song 5".into(), "Song 6".into()])).await;

        // A sign-out can be taken back, with the plays that were not sent.
        s.ask(Order::Out(LastFm));
        until("out", || state(&s, LastFm) == Line::default()).await;
        s.ask(Order::Back);
        until("back", || seen.lock().unwrap().plays[1].ends_with(&["Song 5".into(), "Song 6".into()])).await;
        BOTH.into_iter().for_each(|n| s.ask(Order::Out(n)));
        until("all is gone", || s.lines().iter().all(|l| *l == Line::default())).await;
        until("the files too", || !home.join("scrobble.json").exists() && !home.join("unsent-plays.jsonl").exists()).await;
        let _ = std::fs::remove_dir_all(&home);
    }
}
