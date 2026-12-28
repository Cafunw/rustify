//! A Jam on the panel next to the page: several people add songs to one queue, which plays on the device of the one who
//! began it. Spotify documents none of it, so it is behind a switch that is off, and what an answer does not say is not
//! shown.
use super::*;
use collab::PersonLine;
use rust_glass::geometry::{lerp, smoothstep};
use rustify_core::jam::{Line, Member, Push, Session, Trouble};
use rustify_core::sharing::{self, Invitation};
use sheet::comes;

/// The button of a toast that turns the switch on.
pub const TURN_ON: u64 = u64::MAX - 31;
/// Height of a line with somebody, and of the pattern that a camera reads.
const LINE: f32 = 54.;
const CODE: f32 = 188.;
/// Seconds in which somebody comes in or goes.
const FOLDS: f32 = 0.26;

/// What plays first in a new Jam.
#[derive(Clone)]
pub enum Begin {
    Song(Box<Track>),
    List(Route),
}
/// What Spotify is asked for.
#[derive(Clone)]
pub enum Ask {
    Now,
    Start,
    Look(String),
    Join(String),
    /// The id of the Jam, and whether it is the listener's own, which ends it.
    Leave(String, bool),
    Remove(String, String),
    AddOnly(bool),
    /// The id of the Jam with the address and the title of a song.
    Add(String, String, String),
}
pub enum News {
    Now(Result<Option<Session>, Trouble>),
    Began(Result<Session, Trouble>),
    /// What an invitation leads to, by its secret.
    Looked(String, Result<Session, Trouble>),
    Joined(String, Result<Session, Trouble>),
    Left(Result<(), Trouble>),
    Removed(String, bool),
    AddOnly(bool, bool),
    Added(String, Result<(), Trouble>),
    /// Spotify said something by itself.
    Told(serde_json::Value),
}
/// Somebody in the list, on their way in, there, or on their way out.
struct Seat {
    who: Member,
    came: f64,
    gone: Option<f64>,
    asked: bool,
    waits: bool,
}
struct Asked {
    token: String,
    found: Option<Result<Session, Trouble>>,
}
#[derive(Clone, Copy, PartialEq)]
enum Busy {
    Beginning,
    Joining,
    Leaving,
}
#[derive(Default)]
pub struct Jam {
    now: Option<Session>,
    seats: Vec<Seat>,
    busy: Option<Busy>,
    /// Why the last try to begin or to join one did not work.
    trouble: Option<Trouble>,
    /// What plays once it has begun.
    begin: Option<Begin>,
    asked: Option<Asked>,
    /// An invitation that waits for the switch.
    waits: Option<String>,
    /// The link to Spotify over which the last question went out.
    linked: String,
    code: Option<(String, Option<qr::Qr>)>,
    inviting: bool,
    asks_end: bool,
    /// What the listener writes into the field for a link.
    link: String,
    /// Songs for the queue of a friend, one after the other so that they keep their order. The first is on its way.
    adds: std::collections::VecDeque<(String, String)>,
    /// When what is on the panel came, for the way in.
    came: Option<f64>,
}
impl Jam {
    /// Takes what Spotify says about it. Returns the names of those who came and of those who went, once it was known before.
    fn took(&mut self, now: Session, time: f64) -> [Vec<String>; 2] {
        let old = self.now.take().filter(|o| o.id == now.id);
        if let Some(old) = old.as_ref().filter(|o| now.at > 0 && now.at < o.at) {
            // What is on its way for longer than something newer says nothing.
            self.now = Some(old.clone());
            return Default::default();
        }
        let names = |all: Vec<&Member>| all.into_iter().map(|m| m.name.clone()).collect();
        let told = old.as_ref().map_or_else(Default::default, |o| [names(now.more_than(o)), names(o.more_than(&now))]);
        if old.is_none() {
            self.seats.clear();
            (self.came, self.inviting) = (None, now.mine && now.people.len() < 2)
        }
        let mut before = std::mem::take(&mut self.seats);
        self.seats = now.people.iter().map(|p| match before.iter().position(|s| s.who.id == p.id && s.gone.is_none()) {
            Some(at) => Seat { who: p.clone(), ..before.remove(at) },
            None => Seat { who: p.clone(), came: if old.is_some() { time } else { f64::MIN }, gone: None, asked: false, waits: false },
        }).collect();
        // Those who went fold together below the others.
        before.retain(|s| s.gone.is_none_or(|at| time - at < FOLDS as f64));
        self.seats.extend(before.into_iter().map(|s| Seat { gone: s.gone.or(Some(time)), ..s }));
        self.now = Some(now);
        told
    }
    fn over(&mut self) {
        *self = Self { linked: std::mem::take(&mut self.linked), ..Default::default() }
    }
    pub fn is_on(&self) -> bool {
        self.now.is_some()
    }
    /// Whether the music of somebody else is what the listener adds to.
    pub fn is_guest(&self) -> bool {
        self.now.as_ref().is_some_and(|s| !s.mine)
    }
    #[cfg(feature = "lab")]
    pub fn is_quiet(&self) -> bool {
        self.adds.is_empty()
    }
    #[cfg(feature = "lab")]
    pub fn code_size(&self) -> Option<usize> {
        self.code.as_ref()?.1.as_ref().map(|q| q.size)
    }
}
fn called(name: &str) -> &str {
    if name.is_empty() { tr("Somebody") } else { name }
}
fn why(t: Trouble) -> &'static str {
    match t {
        Trouble::Away => tr("Spotify could not be reached."),
        Trouble::Refused => tr("Spotify does not offer this here."),
        Trouble::Premium => tr("Only somebody with Spotify Premium can begin a Jam."),
        Trouble::Full => tr("This Jam is full."),
        Trouble::Over => tr("This Jam is over."),
    }
}

impl Jobs {
    fn jam(&self, line: Option<Line>, ask: Ask) {
        let j = self.clone();
        tokio::spawn(async move {
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                tokio::time::sleep(lab::fixture::LATENCY).await;
                return j.send(Event::Jam(lab::fixture::jam(ask)));
            }
            async fn of<T>(work: impl std::future::Future<Output = Result<T, rustify_core::SpotifyError>>) -> Result<T, Trouble> {
                match worker::in_time(async { Ok::<_, ()>(work.await) }).await {
                    Some(Ok(t)) => Ok(t),
                    Some(Err(e)) => Err(Trouble::of(&e)),
                    None => Err(Trouble::Away),
                }
            }
            let news = match (line, ask) {
                (Some(l), Ask::Now) => News::Now(of(l.current()).await),
                (Some(l), Ask::Start) => News::Began(of(l.start()).await),
                (Some(l), Ask::Look(token)) => {
                    let found = of(l.invitation(&token)).await;
                    News::Looked(token, found)
                }
                (Some(l), Ask::Join(token)) => {
                    let attempt = uuid::Uuid::new_v4().to_string();
                    let found = of(l.join(&token, &attempt)).await;
                    News::Joined(token, found)
                }
                (Some(l), Ask::Leave(id, mine)) => News::Left(of(l.leave(&id, mine)).await),
                (Some(l), Ask::Remove(id, who)) => {
                    let done = of(l.remove(&id, &who)).await.is_ok();
                    News::Removed(who, done)
                }
                (Some(l), Ask::AddOnly(on)) => News::AddOnly(on, of(l.add_only(on)).await.is_ok()),
                (Some(l), Ask::Add(id, uri, title)) => News::Added(title, of(l.add(&id, &uri)).await),
                // Without the link of Connect nobody can be asked.
                (None, Ask::Now) => return,
                (None, Ask::Start) => News::Began(Err(Trouble::Away)),
                (None, Ask::Look(token)) => News::Looked(token, Err(Trouble::Away)),
                (None, Ask::Join(token)) => News::Joined(token, Err(Trouble::Away)),
                (None, Ask::Leave(..)) => News::Left(Err(Trouble::Away)),
                (None, Ask::Remove(_, who)) => News::Removed(who, false),
                (None, Ask::AddOnly(on)) => News::AddOnly(on, false),
                (None, Ask::Add(_, _, title)) => News::Added(title, Err(Trouble::Away)),
            };
            j.send(Event::Jam(news))
        });
    }
}

impl Desk {
    fn ask_jam(&self, ask: Ask) {
        let c = &self.v.connect;
        let line = (c.connected && !c.connection.is_empty()).then(|| Line { api: self.jobs.api.clone(), device: self.extra.connect_id.clone(), connection: c.connection.clone() });
        self.jobs.jam(line, ask)
    }
    /// Asks once for each new link to Spotify whether there is a Jam already, which may have begun on another device.
    pub fn jam_linked(&mut self) {
        let c = &self.v.connect;
        if self.extra.jam && c.connected && c.connection != self.v.jam.linked {
            self.v.jam.linked.clone_from(&self.v.connect.connection);
            self.ask_jam(Ask::Now)
        }
    }
    /// Turns the whole thing on or off. A Jam does not go on without the panel that can end it.
    pub fn use_jam(&mut self, on: bool) {
        self.extra.jam = on;
        if on {
            self.v.jam.linked.clear();
            self.jam_linked()
        } else {
            if let Some(s) = &self.v.jam.now {
                self.ask_jam(Ask::Leave(s.id.clone(), s.mine))
            }
            self.v.jam = Jam::default();
            if self.v.pane == Pane::Jam {
                self.v.pane = Pane::None
            }
        }
        self.save()
    }
    pub fn can_begin_jam(&self) -> bool {
        self.extra.jam && !self.v.jam.is_on() && self.v.jam.busy.is_none()
    }
    /// Begins a Jam, and plays `begin` once there is one.
    pub fn begin_jam(&mut self, begin: Option<Begin>) {
        (self.v.pane, self.v.jam.begin, self.v.jam.asked) = (Pane::Jam, begin.or(self.v.jam.begin.take()), None);
        if self.v.connect.connected && self.can_begin_jam() {
            (self.v.jam.busy, self.v.jam.trouble) = (Some(Busy::Beginning), None);
            self.ask_jam(Ask::Start)
        }
    }
    /// A link asks the listener to join one.
    pub fn invited_to_jam(&mut self, ctx: &mut Context, token: String) {
        if !self.extra.jam {
            self.v.jam.waits = Some(token);
            return ctx.toast_action(Some(Icon::Broadcast), tr("This link leads to a Jam, which Rustify can only do as a beta so far."), tr("Turn on"), TURN_ON);
        }
        self.v.expanded = false;
        self.v.pane = Pane::Jam;
        if self.v.jam.now.as_ref().is_some_and(|s| s.token == token) {
            return;
        }
        self.v.jam.asked = Some(Asked { token: token.clone(), found: None });
        (self.v.jam.trouble, self.v.jam.came) = (None, None);
        self.ask_jam(Ask::Look(token))
    }
    /// The listener wants it on, because of the link they opened.
    pub fn jam_wanted(&mut self, ctx: &mut Context) {
        let token = self.v.jam.waits.take();
        self.use_jam(true);
        if let Some(token) = token {
            self.invited_to_jam(ctx, token)
        }
    }
    /// As a guest the listener adds songs to the queue of the host. Returns whether that is so.
    pub fn add_to_jam(&mut self, song: &Track) -> bool {
        let guest = self.v.jam.is_guest();
        if guest {
            self.v.jam.adds.push_back((song.uri.clone(), song.title.clone()));
            if self.v.jam.adds.len() == 1 {
                self.add_next_to_jam()
            }
        }
        guest
    }
    fn add_next_to_jam(&self) {
        let (Some(s), Some((uri, title))) = (&self.v.jam.now, self.v.jam.adds.front()) else { return };
        if uri.starts_with("spotify:") && !uri.starts_with("spotify:local:") {
            self.ask_jam(Ask::Add(s.id.clone(), uri.clone(), title.clone()))
        } else {
            // A file of this computer is nothing that the others could play.
            self.jobs.send(Event::Jam(News::Added(title.clone(), Err(Trouble::Refused))))
        }
    }
    pub fn jam_news(&mut self, ctx: &mut Context, news: News) {
        if !self.extra.jam {
            // What was still on its way when the switch went off does not go on unseen.
            if let News::Began(Ok(s)) | News::Joined(_, Ok(s)) = news {
                self.ask_jam(Ask::Leave(s.id, s.mine))
            }
            return;
        }
        ctx.request_repaint();
        let warn = |ctx: &mut Context, said: &str| ctx.toast(Some(Icon::Warning), said);
        match news {
            News::Now(Ok(Some(s))) => self.jam_now(ctx, s),
            News::Now(Ok(None)) => {
                if self.v.jam.is_on() && self.v.jam.busy.is_none() {
                    self.jam_over(ctx, tr("The Jam is over"))
                }
            }
            News::Now(Err(_)) => (),
            News::Began(found) => {
                self.v.jam.busy = None;
                match found {
                    Ok(s) => {
                        self.jam_now(ctx, s);
                        match self.v.jam.begin.take() {
                            Some(Begin::Song(t)) => self.single(&t),
                            Some(Begin::List(r)) => self.play_route(ctx, r),
                            None => (),
                        }
                    }
                    Err(e) => self.v.jam.trouble = Some(e),
                }
            }
            News::Looked(token, found) => {
                if let Some(a) = self.v.jam.asked.as_mut().filter(|a| a.token == token) {
                    a.found = Some(found);
                    self.v.jam.came = None
                }
            }
            News::Joined(token, found) => {
                self.v.jam.busy = None;
                match found {
                    Ok(s) => {
                        self.v.jam.asked = None;
                        self.jam_now(ctx, s)
                    }
                    Err(e) if self.v.jam.asked.as_ref().is_some_and(|a| a.token == token) => self.v.jam.trouble = Some(e),
                    Err(_) => (),
                }
            }
            News::Left(Ok(())) => {
                let mine = !self.v.jam.is_guest();
                if self.v.jam.is_on() {
                    self.jam_over(ctx, if mine { tr("The Jam is over") } else { tr("You are out of the Jam") })
                }
            }
            News::Left(Err(e)) => {
                (self.v.jam.busy, self.v.jam.asks_end) = (None, false);
                warn(ctx, why(e))
            }
            News::Removed(who, done) => {
                if let Some(s) = self.v.jam.seats.iter_mut().find(|s| s.who.id == who && s.gone.is_none()) {
                    (s.asked, s.waits) = (false, false);
                    s.gone = done.then_some(ctx.time)
                }
                if done {
                    if let Some(s) = &mut self.v.jam.now {
                        s.people.retain(|p| p.id != who)
                    }
                } else {
                    warn(ctx, tr("Spotify did not remove this person from the Jam"))
                }
            }
            News::AddOnly(on, done) => {
                if !done {
                    if let Some(s) = &mut self.v.jam.now {
                        s.add_only = !on
                    }
                    warn(ctx, tr("Spotify did not change that"))
                }
            }
            News::Added(title, done) => {
                self.v.jam.adds.pop_front();
                match done {
                    Ok(()) => (),
                    Err(Trouble::Over) => {
                        self.v.jam.adds.clear();
                        self.ask_jam(Ask::Now)
                    }
                    Err(_) => warn(ctx, &tf("“{song}” could not be added to the queue of the Jam", &[("song", &title)])),
                }
                self.add_next_to_jam()
            }
            News::Told(v) => match rustify_core::jam::push(&v) {
                Some(Push::Now(s)) => self.jam_now(ctx, *s),
                Some(Push::Over) if self.v.jam.is_on() => self.jam_over(ctx, tr("The Jam is over")),
                Some(Push::Left) if self.v.jam.is_on() => self.jam_over(ctx, tr("You are out of the Jam")),
                Some(Push::Removed) if self.v.jam.is_on() => self.jam_over(ctx, tr("The host has removed you from the Jam")),
                Some(Push::Ask) => self.ask_jam(Ask::Now),
                _ => (),
            },
        }
    }
    fn jam_now(&mut self, ctx: &mut Context, now: Session) {
        let told = self.v.jam.took(now, ctx.time);
        // On the panel itself they are seen to come and go.
        if self.v.pane != Pane::Jam {
            for (names, said) in told.iter().zip(["{name} is in the Jam now", "{name} has left the Jam"]) {
                for name in names {
                    ctx.toast(Some(Icon::Broadcast), tf(said, &[("name", called(name))]))
                }
            }
        }
    }
    fn jam_over(&mut self, ctx: &mut Context, said: &str) {
        self.v.jam.over();
        ctx.toast(Some(Icon::Broadcast), said)
    }

    /// The way to the panel from the one with the devices. Returns how much room it takes there.
    pub fn jam_line(&mut self, ui: &mut Ui, a: Rect) -> f32 {
        if !self.extra.jam {
            return 0.;
        }
        let tall = 54.;
        let b = sub(a, 0., 0., a.width(), tall);
        let (r, h) = hit(ui, "to-jam", b, tr("Jam"));
        let on = ui.ctx.animate_bool(r.id.with("on"), self.v.jam.is_on(), Tuning::SMOOTH).clamp(0., 1.);
        card(ui, "to-jam-card", b, 16., on * 0.6);
        ui.painter().fill(b, 16., text_color().fade(0.06 * h));
        ui.painter().icon(vec2(b.left() + 28., b.center().y), 21., Icon::Broadcast, muted_color().lerp(accent_color(), on));
        let said = match &self.v.jam.now {
            Some(s) => i18n::tn("{count} person", "{count} people", s.people.len() as u64),
            None => tr("Listen together, with one queue for all").to_owned(),
        };
        text_snug(ui, sub(b, 52., 8., b.width() - 84., 20.), tr("Jam"), 14.5, Weight::Semibold, text_color());
        text_snug(ui, sub(b, 52., 28., b.width() - 84., 18.), &said, 12.5, Weight::Regular, muted_color());
        ui.painter().icon(vec2(b.right() - 20., b.center().y), 13., Icon::ChevronRight, muted_color().lerp(text_color(), h));
        if r.clicked() {
            self.flip(Pane::Jam)
        }
        tall + if css::apple() { 8. } else { 12. }
    }
    /// How many people are in the Jam, on the button of the devices.
    pub fn jam_mark(&mut self, ui: &mut Ui, b: Rect) {
        let n = self.v.jam.now.as_ref().map_or(0, |s| s.people.len());
        let t = ui.ctx.animate_bool(ui.make_id("jam-mark"), n > 0, Tuning::SMOOTH);
        if t < 0.01 {
            return;
        }
        let said = n.max(1).to_string();
        let w = (ui.ctx.measure(&said, 9.5, Weight::Bold).x + 7.).max(14.);
        let mark = Rect::from_center_size(vec2(b.right() - 7., b.top() + 8.), vec2(w, 14.) * t);
        ui.painter().fill(mark, Corner::Capsule, accent_color());
        let old = ui.opacity;
        ui.opacity *= t.clamp(0., 1.);
        center(ui, Rect::from_center_size(mark.center(), vec2(w, 14.)), &said, 9.5, Weight::Bold, ink_color());
        ui.opacity = old
    }

    /// The panel.
    pub fn jam_pane(&mut self, ui: &mut Ui) {
        let c = &self.v.connect;
        if self.extra.no_connect {
            if state(ui, Icon::Broadcast, tr("A Jam needs Spotify Connect"), tr("The others reach the queue on this computer through it."), Some((tr("Turn on"), Icon::Check))) {
                self.sync_devices(true)
            }
            return;
        }
        if !c.connected && !self.v.jam.is_on() {
            let waits = matches!(c.status.as_str(), "" | "Off" | "Connecting…" | "Refreshing session");
            if waits {
                let a = row(ui, 120.);
                spinner(ui, a.center(), 1.);
                center(ui, sub(a, 0., 84., a.width(), 24.), tr("Connecting…"), 13.5, Weight::Medium, muted_color())
            } else if state(ui, Icon::Broadcast, tr("Spotify Connect is offline."), tr(&c.status.clone()), Some((tr("Try again"), Icon::Repeat))) {
                self.connect.refresh()
            }
            return;
        }
        let came = *self.v.jam.came.get_or_insert(ui.ctx.time);
        let (age, tall) = (ui.ctx.time - came, ui.available_height());
        ScrollArea::new().id("jam").height(tall).fade(4., 18.).show(ui, |ui| {
            ui.spacing = 0.;
            if self.v.jam.asked.is_some() {
                self.jam_invitation(ui, age)
            } else if self.v.jam.is_on() {
                self.jam_there(ui, age)
            } else {
                self.jam_none(ui, age)
            }
            ui.space(16.)
        });
    }
    /// Nobody is together yet.
    fn jam_none(&mut self, ui: &mut Ui, age: f64) {
        come(ui, age, 0, |ui| {
            let a = row(ui, 96.);
            let mid = vec2(a.center().x, a.top() + 52.);
            ui.painter().fill(Rect::from_center_size(mid, Vec2::splat(68.)), Corner::Capsule, accent_color().fade(0.18));
            ui.painter().icon(mid, 34., Icon::Broadcast, accent_color());
            wrapped(ui, tr("Listen together"), 18., Weight::Bold, text_color());
            ui.space(6.);
            wrapped(ui, tr("Everybody who joins adds songs to one queue. It plays here, on this computer."), 13.5, Weight::Regular, muted_color());
            ui.space(16.)
        });
        come(ui, age, 1, |ui| {
            let a = row(ui, 40.);
            let label = tr("Start a Jam");
            let w = button_width(ui, label, 14., 60., 150.).min(a.width());
            if self.v.jam.busy == Some(Busy::Beginning) {
                spinner(ui, a.center(), 1.)
            } else if pill(ui, "begin-jam", Rect::from_center_size(a.center(), vec2(w, 40.)), label, Some(Icon::Broadcast), true) {
                self.begin_jam(None)
            }
            self.jam_trouble(ui);
            ui.space(26.)
        });
        come(ui, age, 2, |ui| {
            wrapped(ui, tr("Or join one of a friend"), 13.5, Weight::Semibold, text_color());
            ui.space(8.);
            let a = row(ui, 42.);
            let r = ui.in_rect("jam-link", a, |ui| ui.add(TextEdit::new(&mut self.v.jam.link).hint(tr("Paste the link to it")).width(a.width()).corner(14.)));
            // A link comes as a whole, and is taken as soon as it is one.
            let typed = self.v.jam.link.trim().to_owned();
            if !r.changed && !(r.focused && ui.ctx.input.take_key(Key::Enter)) || typed.is_empty() {
                return;
            }
            match sharing::invitation(&typed) {
                Some(what @ (Invitation::Jam(_) | Invitation::Short(_))) => {
                    self.v.jam.link.clear();
                    ui.ctx.set_focus(None);
                    self.invited(ui.ctx, what)
                }
                _ if r.changed => (),
                _ => ui.ctx.toast(Some(Icon::Info), tr("This is no link to a Jam")),
            }
        })
    }
    /// Why it did not work, below the button.
    fn jam_trouble(&mut self, ui: &mut Ui) {
        let id = ui.make_id("jam-trouble");
        let t = ui.ctx.animate_bool(id, self.v.jam.trouble.is_some(), Tuning::SMOOTH).clamp(0., 1.);
        if let Some(e) = self.v.jam.trouble.filter(|_| t > 0.01) {
            let old = ui.opacity;
            ui.opacity *= t;
            ui.space(12. * t);
            wrapped(ui, why(e), 13., Weight::Medium, text_color());
            ui.opacity = old
        }
    }
    /// A link leads to the Jam of somebody else.
    fn jam_invitation(&mut self, ui: &mut Ui, age: f64) {
        let Some(asked) = self.v.jam.asked.take() else { return };
        let mut keeps = true;
        match &asked.found {
            None => {
                let a = row(ui, 160.);
                spinner(ui, a.center(), 1.)
            }
            Some(Err(e)) => {
                let away = *e == Trouble::Away;
                let detail = if away { "" } else { tr("Ask for a new link.") };
                let action = if away { (tr("Try again"), Icon::Repeat) } else { (tr("OK"), Icon::Check) };
                if state(ui, Icon::Broadcast, why(*e), detail, Some(action)) {
                    keeps = false;
                    if away {
                        self.invited_to_jam(ui.ctx, asked.token.clone())
                    }
                }
            }
            Some(Ok(s)) => {
                come(ui, age, 0, |ui| self.jam_faces(ui, s, age));
                come(ui, age, 1, |ui| {
                    let host = s.host().map(|h| called(&h.name)).unwrap_or(tr("Somebody"));
                    wrapped(ui, &tf("{name} wants to listen with you", &[("name", host)]), 17., Weight::Bold, text_color());
                    ui.space(6.);
                    wrapped(ui, &jam_place(s), 13.5, Weight::Regular, muted_color());
                    ui.space(10.);
                    wrapped(ui, tr("The music plays there, not here. You add songs to its queue."), 13.5, Weight::Regular, muted_color());
                    if let Some(own) = &self.v.jam.now {
                        ui.space(10.);
                        wrapped(ui, if own.mine { tr("Your own Jam ends when you join.") } else { tr("You leave the other Jam when you join.") }, 13.5, Weight::Medium, text_color())
                    }
                    ui.space(18.)
                });
                come(ui, age, 2, |ui| {
                    let a = row(ui, 40.);
                    let full = s.is_full();
                    if self.v.jam.busy == Some(Busy::Joining) {
                        return spinner(ui, a.center(), 1.);
                    }
                    let labels = [tr("Not now"), tr("Join")];
                    let w = labels.map(|l| button_width(ui, l, 14., 40., 96.));
                    let n = if full { 1 } else { 2 };
                    let all: f32 = w[..n].iter().sum::<f32>() + 10. * (n - 1) as f32;
                    let mut x = a.center().x - all * 0.5;
                    for i in 0..n {
                        let b = rect(x, a.top(), w[i], 40.);
                        x += w[i] + 10.;
                        if !pill(ui, ("jam-join", i), b, labels[i], None, i == 1) {
                            continue;
                        }
                        if i == 0 {
                            keeps = false
                        } else {
                            (self.v.jam.busy, self.v.jam.trouble) = (Some(Busy::Joining), None);
                            self.ask_jam(Ask::Join(asked.token.clone()))
                        }
                    }
                    if full && self.v.jam.trouble.is_none() {
                        ui.space(12.);
                        wrapped(ui, why(Trouble::Full), 13., Weight::Medium, text_color())
                    }
                    self.jam_trouble(ui)
                })
            }
        }
        if keeps {
            self.v.jam.asked = Some(asked)
        } else if self.v.jam.asked.is_none() {
            (self.v.jam.came, self.v.jam.trouble) = (None, None)
        }
    }
    /// Those who are in it lie over each other like cards.
    fn jam_faces(&mut self, ui: &mut Ui, s: &Session, age: f64) {
        let a = row(ui, 92.);
        let (big, step, n) = (62., 44., s.people.len().min(5));
        let mut x = a.center().x - (big + step * n.saturating_sub(1) as f32) * 0.5;
        for (i, p) in s.people.iter().take(n).enumerate() {
            let t = comes(ui, age, i * 2);
            let old = ui.opacity;
            ui.opacity *= t.clamp(0., 1.);
            self.cover(ui, rect(x - 14. * (1. - t), a.top() + 10., big, big), &p.picture, true, Icon::User);
            ui.opacity = old;
            x += step
        }
    }
    /// The Jam that the listener is in.
    fn jam_there(&mut self, ui: &mut Ui, age: f64) {
        let Some(s) = self.v.jam.now.clone() else { return };
        come(ui, age, 0, |ui| {
            let a = row(ui, 58.);
            // Without a name it is only a Jam: "of somebody" is another word in many languages than "somebody".
            let host = s.host().map(|h| h.name.as_str()).filter(|n| !n.is_empty());
            let title = if s.mine { tr("Your Jam").to_owned() } else { host.map_or_else(|| tr("Jam").to_owned(), |host| tf("Jam of {name}", &[("name", host)])) };
            mark_heading(ui, sub(a, 0., 4., a.width(), 24.), &title);
            text_snug(ui, sub(a, 2., 4., a.width() - 4., 24.), &title, 17., Weight::Bold, text_color());
            text_snug(ui, sub(a, 2., 29., a.width() - 4., 20.), &jam_place(&s), 13., Weight::Regular, muted_color())
        });
        if let Some(link) = s.link() {
            come(ui, age, 1, |ui| self.jam_invite(ui, &link, s.is_full()))
        }
        come(ui, age, 2, |ui| {
            if s.mine {
                self.jam_rights(ui, &s)
            } else {
                let l = clamp(ui, tr("“Add to queue” in the menu of a song puts it into the queue of the Jam."), 13., Weight::Regular, ui.available_width() - 4., 4);
                let a = row(ui, l.size.y + 18.);
                ui.painter().text(vec2(a.left() + 2., a.top() + 4.), &l, muted_color())
            }
        });
        self.jam_people(ui, &s, age);
        ui.space(14.);
        come(ui, age, 4, |ui| self.jam_end(ui, &s))
    }
    /// The link into it, as a pattern and as text.
    fn jam_invite(&mut self, ui: &mut Ui, link: &str, full: bool) {
        let a = row(ui, 36.);
        let queue = !self.v.jam.is_guest();
        // Both are equally wide, unless one of the words needs more.
        let whole = a.width() - 10.;
        let wish = [tr("Invite"), tr("Queue")].map(|s| button_width(ui, s, 14., 50., 0.));
        let w = match queue {
            false => a.width(),
            true if wish[0].max(wish[1]) <= whole * 0.5 => whole * 0.5,
            true => (whole * wish[0] / (wish[0] + wish[1])).round(),
        };
        if pill(ui, "jam-invite", sub(a, 0., 0., w, 36.), tr("Invite"), Some(Icon::Plus), self.v.jam.inviting) {
            self.v.jam.inviting ^= true
        }
        // What the others add shows up in the queue that is there anyway.
        if queue && pill(ui, "jam-queue", sub(a, w + 10., 0., whole - w, 36.), tr("Queue"), Some(Icon::MusicQueue), false) {
            self.flip(Pane::Queue)
        }
        ui.space(12.);
        let tuning = match css::skin() {
            Skin::Glass => Tuning::new(0.5, 0.78),
            Skin::Spotify => Tuning::new(0.2, 1.),
            Skin::Apple => Tuning::new(0.46, 1.),
        };
        let id = ui.make_id("jam-invite-open");
        let open = ui.ctx.animate_bool(id, self.v.jam.inviting, tuning);
        if open < 0.004 {
            return;
        }
        if self.v.jam.code.as_ref().is_none_or(|c| c.0 != link) {
            self.v.jam.code = Some((link.to_owned(), qr::Qr::of(link)))
        }
        let code = self.v.jam.code.as_ref().and_then(|c| c.1.as_ref());
        let said = if full { why(Trouble::Full) } else if code.is_some() { tr("Point the camera of a phone at it, or send the link.") } else { tr("Send the link to those you want in it.") };
        let l = ui.layout_text(said, &TextStyle::new(13.).wrap(ui.available_width() - 32.).align(TextAlign::Center));
        let code_h = if code.is_some() { CODE + 14. } else { 0. };
        let whole = 16. + code_h + l.size.y + 12. + 36. + 16.;
        let a = row(ui, ((whole + 12.) * open).max(0.));
        let b = sub(a, 0., 0., a.width(), whole);
        let (clip, old) = (ui.clip, ui.opacity);
        // It opens like a drawer, and what is in it does not get squeezed.
        ui.clip = clip.intersect(Rect { max: vec2(a.right(), a.bottom() - 6. * open.min(1.)), ..a });
        ui.opacity *= smoothstep(0.2, 0.9, open.min(1.));
        surface(ui, Rect { max: vec2(b.right(), b.top() + (whole * open.min(1.))), ..b }, if css::spotify() { 8. } else { 16. }, 0.);
        let mut y = b.top() + 16.;
        if let Some(code) = code {
            let at = Rect::from_center_size(vec2(b.center().x, y + CODE * 0.5), Vec2::splat(CODE));
            let id = ui.make_id("jam-code");
            if let Some(n) = ui.access(id, rust_glass::accessibility::Role::Image, at) {
                n.label(tr("Code with the link to the Jam"));
            }
            code.draw(ui, at, if css::spotify() { 8. } else { 14. });
            y += code_h
        }
        ui.painter().text(vec2(b.center().x - l.size.x * 0.5, y), &l, muted_color());
        y += l.size.y + 12.;
        let w = button_width(ui, tr("Copy link"), 14., 56., 130.).min(b.width() - 32.);
        let enabled = ui.enabled;
        ui.enabled &= self.v.jam.inviting;
        if pill(ui, "jam-copy", Rect::from_center_size(vec2(b.center().x, y + 18.), vec2(w, 36.)), tr("Copy link"), Some(Icon::Link), true) {
            ui.ctx.copy_text(link);
            ui.ctx.toast(Some(Icon::Copy), tr("Invitation link copied"))
        }
        (ui.enabled, ui.clip, ui.opacity) = (enabled, clip, old)
    }
    /// What the guests may do. Only the host says so.
    fn jam_rights(&mut self, ui: &mut Ui, s: &Session) {
        let label = tr("Guests can change what plays");
        let room = ui.available_width() - 72.;
        let l = clamp(ui, label, 14., Weight::Semibold, room, 2);
        let about = clamp(ui, tr("Without it they only add songs to the queue."), 12.5, Weight::Regular, room, 3);
        let tall = l.size.y + about.size.y + 4.;
        let a = row(ui, tall + 18.);
        ui.painter().text(vec2(a.left() + 2., a.top() + 6.), &l, text_color());
        ui.painter().text(vec2(a.left() + 2., a.top() + 8. + l.size.y), &about, muted_color());
        let mut on = !s.add_only;
        let size = if css::spotify() { 36. } else { 52. };
        let r = ui.in_rect("jam-rights", rect(a.right() - size, a.top() + 6. + tall * 0.5 - 16., size, 32.), |ui| ui.add(Toggle::new(&mut on).scale(0.86).tint(accent_color())));
        ui.ctx.access_label(r.id, label);
        if r.changed() {
            if let Some(s) = &mut self.v.jam.now {
                s.add_only = !on
            }
            self.ask_jam(Ask::AddOnly(!on))
        }
    }
    fn jam_people(&mut self, ui: &mut Ui, s: &Session, age: f64) {
        let (now, still) = (ui.ctx.time, ui.ctx.theme.reduce_motion);
        let mut seats = std::mem::take(&mut self.v.jam.seats);
        let mut out = None;
        for (n, p) in seats.iter_mut().enumerate() {
            let phase = |at: f64| if still { 1. } else { stage::phase(now, at, FOLDS as f64) };
            let there = (phase(p.came) * p.gone.map_or(1., |at| 1. - phase(at))).clamp(0., 1.);
            if there < 0.01 {
                continue;
            }
            if there < 1. {
                ui.ctx.request_repaint()
            }
            let a = row(ui, LINE * there);
            let t = comes(ui, age, n + 3);
            let a = rect(a.left() + 2., a.top() + lerp(14., 0., t) - LINE * (1. - there) * 0.5, a.width() - 4., LINE);
            let old = ui.opacity;
            ui.opacity *= t.clamp(0., 1.) * there;
            let who = PersonLine {
                key: &p.who.id,
                name: if p.who.me { tr("You") } else { called(&p.who.name) },
                picture: &p.who.picture,
                part: if p.who.host { tr("Host|of a Jam") } else { tr("Guest") },
                question: tr("Remove this person from the Jam?"),
                can_go: s.can_remove && !p.who.me && !p.who.host && p.gone.is_none(),
            };
            if self.person_line(ui, a, &who, &mut p.asked, p.waits) {
                p.waits = true;
                out = Some(p.who.id.clone())
            }
            ui.opacity = old
        }
        seats.retain(|p| p.gone.is_none_or(|at| now - at < FOLDS as f64));
        self.v.jam.seats = seats;
        if let Some(who) = out {
            self.ask_jam(Ask::Remove(s.id.clone(), who))
        }
    }
    /// The way out. Ending it is asked once more, because it ends for everybody.
    fn jam_end(&mut self, ui: &mut Ui, s: &Session) {
        let a = row(ui, 38.);
        if self.v.jam.busy == Some(Busy::Leaving) {
            return spinner(ui, a.center(), 0.9);
        }
        let leave = |desk: &mut Self| {
            desk.v.jam.busy = Some(Busy::Leaving);
            desk.ask_jam(Ask::Leave(s.id.clone(), s.mine))
        };
        let id = ui.make_id("jam-asks-end");
        let asks = ui.ctx.animate_bool(id, self.v.jam.asks_end, motion::SWIFT).clamp(0., 1.);
        let (enabled, old) = (ui.enabled, ui.opacity);
        if asks < 0.99 {
            let label = if s.mine { tr("End the Jam") } else { tr("Leave the Jam") };
            let w = button_width(ui, label, 14., 44., 140.).min(a.width());
            ui.opacity = old * (1. - asks);
            ui.enabled = enabled && !self.v.jam.asks_end;
            if pill(ui, "jam-end", Rect::from_center_size(a.center(), vec2(w, 38.)), label, None, false) {
                // A guest can come back by the same link.
                if s.mine { self.v.jam.asks_end = true } else { leave(self) }
            }
        }
        if asks > 0.01 {
            ui.opacity = old * asks;
            ui.enabled = enabled && self.v.jam.asks_end;
            let labels = [tr("Cancel"), tr("End it for everybody")];
            let w = labels.map(|l| button_width(ui, l, 14., 34., 80.));
            let all = w[0] + w[1] + 8.;
            let k = (a.width() / all).min(1.);
            let x = a.center().x - all * k * 0.5;
            if pill(ui, "jam-end-no", rect(x, a.top(), w[0] * k, 38.), labels[0], None, false) {
                self.v.jam.asks_end = false
            }
            if button(ui, "jam-end-yes", rect(x + (w[0] + 8.) * k, a.top(), w[1] * k, 38.), labels[1], None, 14., Tone::Danger, true) {
                leave(self)
            }
        }
        (ui.enabled, ui.opacity) = (enabled, old)
    }
}
/// How many people there are, and what it plays on when Spotify says so.
fn jam_place(s: &Session) -> String {
    let people = i18n::tn("{count} person", "{count} people", s.people.len() as u64);
    if s.device.is_empty() { people } else { format!("{people} · {}", tf("Playing on {device}", &[("device", &s.device)])) }
}
/// Draws part `n` of the panel on its way in.
fn come(ui: &mut Ui, age: f64, n: usize, draw: impl FnOnce(&mut Ui)) {
    let t = comes(ui, age, n * 2);
    let old = ui.opacity;
    ui.opacity *= t.clamp(0., 1.);
    draw(ui);
    ui.opacity = old
}
/// Words in the middle, on as many lines as they need.
fn wrapped(ui: &mut Ui, s: &str, size: f32, weight: Weight, c: Color) {
    let l = ui.layout_text(s, &TextStyle::new(size).weight(weight).wrap((ui.available_width() - 12.).max(80.)).align(TextAlign::Center));
    let a = row(ui, l.size.y);
    ui.painter().text(vec2((a.center().x - l.size.x * 0.5).round(), a.top()), &l, c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jam(at: u64, who: &[&str]) -> Session {
        let people = who.iter().enumerate().map(|(n, w)| Member { id: w.to_string(), name: w.to_string(), me: n == 0, host: n == 0, ..Default::default() }).collect();
        Session { id: "s".into(), token: "3vYQ7".into(), people, mine: true, room: 32, at, can_invite: true, can_remove: true, ..Default::default() }
    }
    #[test]
    fn a_jam_tells_who_comes_and_who_goes() {
        let mut j = Jam::default();
        let none: [Vec<String>; 2] = Default::default();
        assert_eq!(j.took(jam(5, &["mira"]), 1.), none, "nobody comes into what was not known before");
        assert!(j.inviting && j.is_on() && !j.is_guest(), "somebody alone invites others");
        assert_eq!(j.took(jam(6, &["mira", "ida"]), 2.), [vec!["ida".to_owned()], vec![]]);
        assert_eq!((j.seats[0].came, j.seats[1].came), (f64::MIN, 2.));
        // What is older than what is known changes nothing.
        assert_eq!(j.took(jam(4, &["mira", "noor"]), 3.), none);
        assert_eq!(j.now.as_ref().unwrap().people[1].name, "ida");
        assert_eq!(j.took(jam(7, &["mira", "noor"]), 4.), [vec!["noor".to_owned()], vec!["ida".to_owned()]]);
        let seats: Vec<_> = j.seats.iter().map(|s| (s.who.name.as_str(), s.gone)).collect();
        assert_eq!(seats, [("mira", None), ("noor", None), ("ida", Some(4.))], "whoever goes is seen to go");
        // Somebody who comes back while they are on their way out is a new line.
        j.took(jam(8, &["mira", "noor", "ida"]), 4.1);
        assert_eq!(j.seats.iter().filter(|s| s.who.id == "ida").count(), 2);
        j.took(jam(9, &["mira", "noor", "ida"]), 9.);
        assert_eq!(j.seats.len(), 3);
        // Another Jam begins anew.
        assert_eq!(j.took(Session { id: "t".into(), mine: false, ..jam(1, &["ida", "mira"]) }, 10.), none);
        assert!(j.is_guest() && !j.inviting && j.seats.len() == 2);
        j.linked = "a".into();
        j.over();
        assert!(!j.is_on() && j.linked == "a");
    }
}
