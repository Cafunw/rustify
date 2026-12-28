//! Playlists of several people: who is in one, the link that invites others into it, and Blends. Nothing is sent and
//! nobody is asked before the listener presses a button.
use super::*;
use changes::Change;
use rust_glass::geometry::lerp;
use rustify_core::sharing::{self, Blend, BlendState, Invitation, Person};
use sheet::{comes, What, LINE};
use std::future::Future;

const FACE: f32 = 38.;
/// Height of the card with the link.
const CARD: f32 = 78.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trouble {
    /// Spotify could not be reached.
    Away,
    /// It said no, or something that nobody here can read.
    Refused,
}
/// What the menus ask for.
#[derive(Clone)]
pub enum Wish {
    /// The people in this playlist: its address, its name, and whether it is the listener's own.
    People(String, String, bool),
    Blend,
}
pub enum News {
    People(String, Option<Vec<Person>>),
    /// The link that was asked for, for this playlist or for a Blend.
    Link(Option<String>, Result<String, Trouble>),
    /// Somebody of this playlist, and whether they are out of it.
    Removed(String, String, bool),
    /// An invitation by its secret, and the playlist that it led to.
    Joined(String, Result<String, Trouble>),
    Blend(String, Result<Blend, Trouble>),
    /// Where a short link leads.
    Whole(Option<String>),
}
enum About {
    List { uri: String, name: String, own: bool },
    NewBlend,
    JoinList { uri: String, token: String },
    JoinBlend { id: String, blend: Option<Result<Blend, Trouble>> },
}
#[derive(PartialEq)]
enum Link {
    None,
    Asked,
    There(String),
}
/// What a line with somebody says.
pub struct PersonLine<'a> {
    pub key: &'a str,
    pub name: &'a str,
    pub picture: &'a ImageSet,
    /// What they are in it.
    pub part: &'a str,
    /// What is asked before they are taken out, where that is possible.
    pub question: &'a str,
    pub can_go: bool,
}
/// One of the people, and what happens to them.
struct Member {
    who: Person,
    /// The listener was asked whether they shall go.
    asks: bool,
    /// Spotify was told to take them out, and when they were out.
    waits: bool,
    gone: Option<f64>,
}
pub struct Open {
    about: About,
    came: f64,
    link: Link,
    /// Nothing until Spotify has answered, and then maybe nobody.
    people: Option<Vec<Member>>,
    joining: bool,
    trouble: Option<Trouble>,
}
impl Open {
    fn new(about: About, came: f64) -> Self {
        Self { about, came, link: Link::None, people: None, joining: false, trouble: None }
    }
    pub fn head(&self) -> (String, String, f32) {
        match &self.about {
            About::List { name, own, .. } => {
                let n = self.people.as_ref().map_or(1, |p| p.iter().filter(|m| m.gone.is_none()).count());
                (tr("Collaborators").into(), name.clone(), (118. + if *own { CARD + 16. } else { 0. } + n.max(1) as f32 * LINE).min(600.))
            }
            About::NewBlend => (tr("Blend|with friends").into(), tr("A playlist that Spotify makes for you and your friends").into(), 252.),
            About::JoinList { .. } => (tr("Invitation").into(), tr("Somebody wants to work on a playlist with you").into(), 308.),
            About::JoinBlend { .. } => (tr("Invitation").into(), tr("Somebody wants to share a Blend with you").into(), 340.),
        }
    }
    fn take_people(&mut self, all: Vec<Person>) {
        self.people = Some(all.into_iter().map(|who| Member { who, asks: false, waits: false, gone: None }).collect())
    }
}

pub async fn asked<T>(work: impl Future<Output = Result<T, rustify_core::SpotifyError>>) -> Result<T, Trouble> {
    match worker::in_time(async { Ok::<_, ()>(work.await) }).await {
        Some(Ok(t)) => Ok(t),
        Some(Err(e)) if sharing::is_refused(&e) => Err(Trouble::Refused),
        _ => Err(Trouble::Away),
    }
}
impl Jobs {
    fn sharing(&self, work: impl Future<Output = News> + Send + 'static) {
        let j = self.clone();
        tokio::spawn(async move { j.send(Event::Sharing(work.await)) });
    }
    fn people(&self, uri: String) {
        let api = self.api.clone();
        self.sharing(async move {
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                tokio::time::sleep(lab::fixture::LATENCY).await;
                return News::People(uri.clone(), lab::fixture::people(&uri));
            }
            let found = worker::in_time(sharing::people(&api, &uri)).await;
            News::People(uri, found)
        })
    }
    /// Asks for a link into this playlist, or into a new Blend.
    fn invite(&self, list: Option<String>) {
        let sp = SpClient::new(self.api.clone());
        self.sharing(async move {
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                tokio::time::sleep(lab::fixture::LATENCY).await;
                let link = lab::fixture::invitation(list.as_deref());
                return News::Link(list, link.ok_or(Trouble::Refused));
            }
            let link = match &list {
                Some(uri) => asked(sp.invite_to_playlist(uri)).await,
                None => asked(sp.invite_to_blend()).await,
            };
            News::Link(list, link)
        })
    }
    fn take_out(&self, uri: String, username: String) {
        let sp = SpClient::new(self.api.clone());
        self.sharing(async move {
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                tokio::time::sleep(lab::fixture::LATENCY).await;
                let done = username != "loop";
                return News::Removed(uri, username, done);
            }
            let done = asked(sp.remove_from_playlist(&uri, &username)).await.is_ok();
            News::Removed(uri, username, done)
        })
    }
    fn blend(&self, id: String) {
        let sp = SpClient::new(self.api.clone());
        self.sharing(async move {
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                tokio::time::sleep(lab::fixture::LATENCY).await;
                let found = lab::fixture::blend(&id);
                return News::Blend(id, found.ok_or(Trouble::Refused));
            }
            let found = asked(sp.blend(&id)).await;
            News::Blend(id, found)
        })
    }
    /// Joins the playlist with this secret, or the Blend with this id.
    fn join(&self, list: Option<String>, secret: String) {
        let sp = SpClient::new(self.api.clone());
        self.sharing(async move {
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                tokio::time::sleep(lab::fixture::LATENCY).await;
                let there = if secret == "over" { Err(Trouble::Refused) } else { Ok(list.unwrap_or("spotify:playlist:blend".into())) };
                return News::Joined(secret, there);
            }
            let there = match list {
                Some(uri) => asked(sp.accept_playlist(&uri, &secret)).await.map(|_| uri),
                None => asked(sp.join_blend(&secret)).await,
            };
            News::Joined(secret, there)
        })
    }
    fn whole_link(&self, short: String) {
        let sp = SpClient::new(self.api.clone());
        self.sharing(async move {
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                return News::Whole(Some("https://open.spotify.com/blend/taste-match/both".into()));
            }
            News::Whole(worker::in_time(sp.whole_link(&short)).await)
        })
    }
}

impl Desk {
    pub fn wish_together(&mut self, ctx: &mut Context, wish: Wish) {
        let about = match wish {
            Wish::Blend => About::NewBlend,
            Wish::People(uri, name, own) => {
                self.jobs.people(uri.clone());
                About::List { uri, name, own }
            }
        };
        let mut open = Open::new(about, ctx.time);
        if let About::List { uri, .. } = &open.about {
            // What the page knows already is there at once.
            if let Some(Page::List(l)) = self.pages.get(&Route::item(uri)).map(AsRef::as_ref).filter(|p| matches!(p, Page::List(l) if !l.people.is_empty())) {
                open.take_people(l.people.clone())
            }
        }
        self.open_sheet(ctx, What::Together(Box::new(open)))
    }
    /// A link asks the listener to join something.
    pub fn invited(&mut self, ctx: &mut Context, what: Invitation) {
        let about = match what {
            Invitation::List { uri, token } => {
                self.ensure(&Route::item(&uri));
                About::JoinList { uri, token }
            }
            Invitation::Blend(id) => {
                self.jobs.blend(id.clone());
                About::JoinBlend { id, blend: None }
            }
            Invitation::Jam(token) => return self.invited_to_jam(ctx, token),
            Invitation::Short(link) => {
                ctx.toast(Some(Icon::Link), tr("Looking up the link…"));
                return self.jobs.whole_link(link);
            }
        };
        self.open_sheet(ctx, What::Together(Box::new(Open::new(about, ctx.time))))
    }
    pub fn told_together(&mut self, ctx: &mut Context, news: News) {
        ctx.request_repaint();
        if let News::Whole(link) = &news {
            // One short link does not lead to another.
            return match link.as_deref().filter(|l| !matches!(sharing::invitation(l), Some(Invitation::Short(_)))) {
                Some(link) => self.open(ctx, link),
                None => ctx.toast(Some(Icon::Warning), tr("This link isn’t available in the catalog")),
            };
        }
        if let News::People(uri, Some(all)) = &news {
            if let Some(Page::List(l)) = self.pages.get_mut(&Route::item(uri)).map(Arc::make_mut) {
                l.people = all.clone()
            }
        }
        let open = match self.v.sheet.as_mut().map(|s| &mut s.what) {
            Some(What::Together(o)) => Some(o),
            _ => None,
        };
        let away = tr("Spotify could not be reached.");
        match news {
            News::People(uri, all) => {
                if let Some(o) = open.filter(|o| matches!(&o.about, About::List { uri: u, .. } if *u == uri)) {
                    let busy = o.people.iter().flatten().any(|m| m.asks || m.waits);
                    match all {
                        Some(all) if !busy => o.take_people(all),
                        None if o.people.is_none() => o.take_people(Vec::new()),
                        _ => (),
                    }
                }
            }
            News::Link(list, link) => {
                let o = open.filter(|o| match &o.about {
                    About::List { uri, .. } => list.as_ref() == Some(uri),
                    About::NewBlend => list.is_none(),
                    _ => false,
                });
                match link {
                    Ok(link) => {
                        ctx.copy_text(&link);
                        ctx.toast(Some(Icon::Copy), tr("Invitation link copied"));
                        if let Some(o) = o {
                            o.link = Link::There(link)
                        }
                    }
                    Err(e) => {
                        ctx.toast(Some(Icon::Warning), if e == Trouble::Away { away } else { tr("Spotify did not make an invitation") });
                        if let Some(o) = o {
                            o.link = Link::None
                        }
                    }
                }
            }
            News::Removed(uri, username, done) => {
                if done {
                    if let Some(Page::List(l)) = self.pages.get_mut(&Route::item(&uri)).map(Arc::make_mut) {
                        l.people.retain(|p| p.username != username)
                    }
                }
                if let Some(m) = open.and_then(|o| o.people.as_mut()?.iter_mut().find(|m| m.who.username == username)) {
                    (m.waits, m.asks) = (false, false);
                    m.gone = done.then_some(ctx.time)
                }
                if !done {
                    ctx.toast(Some(Icon::Warning), tr("Spotify did not remove this person from the playlist"))
                }
            }
            News::Blend(id, found) => {
                if let Some(About::JoinBlend { id: of, blend }) = open.map(|o| &mut o.about) {
                    if *of == id {
                        *blend = Some(found)
                    }
                }
            }
            News::Joined(secret, there) => {
                let Some(o) = open.filter(|o| match &o.about {
                    About::JoinList { token, .. } => *token == secret,
                    About::JoinBlend { id, .. } => *id == secret,
                    _ => false,
                }) else {
                    return;
                };
                o.joining = false;
                match there {
                    Ok(uri) => {
                        self.leave_sheet(ctx.time);
                        ctx.toast(Some(Icon::Friends), tr("You are in this playlist now"));
                        self.joined_list(&uri)
                    }
                    Err(e) => o.trouble = Some(e),
                }
            }
            News::Whole(_) => (),
        }
    }
    /// Opens a playlist that the listener is in from now on, and keeps it among the others.
    fn joined_list(&mut self, uri: &str) {
        let route = Route::item(uri);
        self.v.together_joined = Some(uri.to_owned());
        self.reload(route.clone());
        self.go(route)
    }
    /// A playlist that was just joined belongs into the library, once its name is known.
    pub fn keep_joined(&mut self, ctx: &mut Context) {
        let Some(uri) = self.v.together_joined.clone() else { return };
        let Some(Page::List(l)) = self.pages.get(&Route::item(&uri)).map(AsRef::as_ref) else { return };
        let item = LibraryItem { uri: uri.clone(), kind: LibraryKind::Playlist, name: l.title.clone(), subtitle: l.owner.clone(), art: l.art.clone(), ..Default::default() };
        self.v.together_joined = None;
        if !self.saved(&uri) {
            self.change(ctx, Change::Save(item, true))
        }
    }
    /// Whether several people work on this playlist, as far as its page has told.
    pub fn several(&self, uri: &str) -> bool {
        matches!(self.pages.get(&Route::item(uri)).map(AsRef::as_ref), Some(Page::List(l)) if l.people.len() > 1)
    }
    /// Whether this is the listener.
    fn is_me(&self, who: &Person) -> bool {
        who.username.eq_ignore_ascii_case(&self.jobs.user)
    }

    /// Draws what it is about. Returns whether that is all.
    pub fn together_sheet(&mut self, ui: &mut Ui, o: &mut Open) -> bool {
        match &o.about {
            About::List { uri, own, .. } => {
                let (uri, own) = (uri.clone(), *own);
                self.list_people(ui, o, &uri, own);
                false
            }
            About::NewBlend => {
                let about = tr("A Blend is for up to ten people. It is in the library of everybody who has joined, and changes with what all of you play.");
                let l = clamp(ui, about, 14., Weight::Regular, ui.available_width(), 4);
                let a = row(ui, l.size.y + 20.);
                ui.painter().text(vec2(a.left(), a.top() + 4.), &l, muted_color());
                if link_card(ui, &o.link, tr("Whoever has the link can join."), tr("Send it to those you want in it.")) {
                    self.copy_invitation(ui.ctx, &mut o.link, None)
                }
                false
            }
            About::JoinList { uri, token } => {
                let (uri, token) = (uri.clone(), token.clone());
                self.join_list(ui, o, uri, token)
            }
            About::JoinBlend { .. } => self.join_blend(ui, o),
        }
    }
    /// Copies the link that is there already, or asks for one.
    fn copy_invitation(&mut self, ctx: &mut Context, link: &mut Link, list: Option<String>) {
        if let Link::There(link) = link {
            ctx.copy_text(link.as_str());
            return ctx.toast(Some(Icon::Copy), tr("Invitation link copied"));
        }
        if *link == Link::None {
            *link = Link::Asked;
            self.jobs.invite(list)
        }
    }
    fn list_people(&mut self, ui: &mut Ui, o: &mut Open, uri: &str, own: bool) {
        if own {
            if link_card(ui, &o.link, tr("Whoever has the link can add, move and remove songs."), tr("It works for 7 days.")) {
                self.copy_invitation(ui.ctx, &mut o.link, Some(uri.to_owned()))
            }
            ui.space(16.)
        }
        let (now, still) = (ui.ctx.time, ui.ctx.theme.reduce_motion);
        let Some(people) = o.people.as_mut() else {
            let a = row(ui, LINE);
            return spinner(ui, a.center(), 1.);
        };
        if people.is_empty() {
            let a = row(ui, LINE);
            return center(ui, a, tr("Spotify does not say who works on this playlist."), 14., Weight::Regular, muted_color());
        }
        let (age, tall) = (now - o.came, ui.available_height());
        let mut out = None;
        ScrollArea::new().id("people").height(tall).fade(8., 18.).show(ui, |ui| {
            ui.spacing = 0.;
            for (n, m) in people.iter_mut().enumerate() {
                // Those who are out fold together, and the others move up.
                let left = m.gone.map_or(1., |at| if still { 0. } else { 1. - stage::phase(now, at, 0.24) }).clamp(0., 1.);
                if left < 0.01 {
                    continue;
                }
                if left < 1. {
                    ui.ctx.request_repaint()
                }
                let a = row(ui, LINE * left);
                let t = comes(ui, age, n);
                let a = rect(a.left(), a.top() + lerp(14., 0., t) - LINE * (1. - left) * 0.5, a.width(), LINE);
                let old = ui.opacity;
                ui.opacity *= t.clamp(0., 1.) * left;
                let me = self.is_me(&m.who);
                if self.member(ui, a, m, own && !me && !m.who.owner, me) {
                    m.waits = true;
                    out = Some(m.who.username.clone())
                }
                ui.opacity = old
            }
        });
        if let Some(who) = out {
            self.jobs.take_out(uri.to_owned(), who)
        }
    }
    fn member(&mut self, ui: &mut Ui, a: Rect, m: &mut Member, can_go: bool, me: bool) -> bool {
        let who = PersonLine {
            key: &m.who.username,
            name: if me { tr("You") } else { &m.who.name },
            picture: &m.who.picture,
            part: if m.who.owner { tr("Owner") } else { tr("Collaborator") },
            question: tr("Remove this person from the playlist?"),
            can_go,
        };
        self.person_line(ui, a, &who, &mut m.asks, m.waits)
    }
    /// A line with somebody. Returns whether they shall go, which is asked once more before.
    pub fn person_line(&mut self, ui: &mut Ui, a: Rect, who: &PersonLine, asked: &mut bool, waits: bool) -> bool {
        let (name, can_go) = (who.name, who.can_go);
        let id = ui.make_id(("member", who.key));
        let asks = ui.ctx.animate_bool(id, *asked || waits, motion::SWIFT).clamp(0., 1.);
        self.cover(ui, rect(a.left(), a.center().y - FACE * 0.5, FACE, FACE), who.picture, true, Icon::User);
        let (no, yes) = (tr("Cancel"), tr("Remove"));
        let w = [button_width(ui, no, 13., 26., 60.), button_width(ui, yes, 13., 26., 60.)];
        let keeps = if can_go { lerp(44., w[0] + w[1] + 24., asks) } else { 8. };
        let old = ui.opacity;
        // The question takes the place of what they are.
        // Next to the buttons there may be too little room for it, and they say enough.
        let room = a.width() - FACE - 38. - w[0] - w[1];
        let fits = ui.ctx.measure(who.question, 12.5 * 0.86, Weight::Regular).x <= room;
        for (said, t) in [(who.part, 1. - 2. * asks), (if fits { who.question } else { "" }, 2. * asks - 1.)] {
            if t > 0.01 && !said.is_empty() {
                ui.opacity = old * t;
                text_snug(ui, rect(a.left() + FACE + 14., a.center().y + 1., a.width() - FACE - 14. - keeps, 18.), said, 12.5, Weight::Regular, MUTED)
            }
        }
        ui.opacity = old;
        text_snug(ui, rect(a.left() + FACE + 14., a.center().y - 20., a.width() - FACE - 14. - keeps, 22.), name, 14.5, Weight::Semibold, text_color());
        if !can_go {
            return false;
        }
        if waits {
            sized_spinner(ui, vec2(a.right() - 20., a.center().y), 0.9, 7.);
            return false;
        }
        let mut go = false;
        if asks < 0.99 {
            ui.opacity = old * (1. - asks);
            let (on, b) = (ui.enabled, rect(a.right() - 38., a.center().y - 17., 34., 34.));
            ui.enabled = on && !*asked;
            *asked |= icon(ui, ("member-out", who.key), b, Icon::Close, &tf("Remove {name}", &[("name", name)]), false);
            ui.enabled = on
        }
        if asks > 0.01 {
            ui.opacity = old * asks;
            let (on, x) = (ui.enabled, a.right() - 4. - w[1] + 14. * (1. - asks));
            ui.enabled = on && *asked;
            go = button(ui, ("member-yes", who.key), rect(x, a.center().y - 15., w[1], 30.), yes, None, 13., Tone::Danger, true);
            if button(ui, ("member-no", who.key), rect(x - w[0] - 8., a.center().y - 15., w[0], 30.), no, None, 13., Tone::Main, false) {
                *asked = false
            }
            ui.enabled = on
        }
        ui.opacity = old;
        go
    }
    fn join_list(&mut self, ui: &mut Ui, o: &mut Open, uri: String, token: String) -> bool {
        let page = self.pages.get(&Route::item(&uri)).cloned();
        let a = ui.available();
        let Some(Page::List(l)) = page.as_deref() else {
            if self.errors.contains_key(&Route::item(&uri)) {
                center(ui, rect(a.left(), a.top(), a.width(), a.height() - 50.), tr("Couldn’t load this playlist"), 15., Weight::Regular, MUTED)
            } else {
                spinner(ui, vec2(a.center().x, a.center().y - 20.), 1.)
            }
            return false;
        };
        let t = comes(ui, ui.ctx.time - o.came, 0).clamp(0., 1.);
        let b = rect(a.left(), a.top() + 10. + 10. * (1. - t), 92., 92.);
        let old = ui.opacity;
        ui.opacity *= t;
        self.cover(ui, b, &l.art, false, Icon::Music);
        let w = a.right() - b.right() - 18.;
        text_snug(ui, rect(b.right() + 18., b.top() + 12., w, 26.), &l.title, 18., Weight::Bold, text_color());
        let songs = i18n::tn("{count} song", "{count} songs", l.total_tracks);
        let detail = if l.owner == "You" { songs } else { format!("{} · {songs}", l.owner) };
        text_snug(ui, rect(b.right() + 18., b.top() + 40., w, 20.), &detail, 13.5, Weight::Regular, MUTED);
        ui.opacity = old;
        let there = l.owner == "You" || l.people.iter().any(|p| self.is_me(p));
        if there {
            text(ui, rect(a.left(), a.bottom() - 74., a.width(), 22.), tr("You are in this playlist already."), 13.5, Weight::Medium, muted_color())
        } else if let Some(e) = o.trouble {
            did_not_work(ui, e)
        }
        let join = (!there && o.trouble != Some(Trouble::Refused)).then(|| tr("Join"));
        match answers(ui, o, Some(tr("Open playlist")), join) {
            [true, _] => {
                (o.joining, o.trouble) = (true, None);
                self.jobs.join(Some(uri), token);
                false
            }
            [_, true] => {
                self.go(Route::item(&uri));
                true
            }
            _ => false,
        }
    }
    fn join_blend(&mut self, ui: &mut Ui, o: &mut Open) -> bool {
        let About::JoinBlend { id, blend } = &o.about else { return true };
        let a = ui.available();
        let b = match blend {
            None => {
                spinner(ui, vec2(a.center().x, a.center().y - 10.), 1.);
                return false;
            }
            Some(Ok(b)) if b.state != BlendState::Gone => b,
            Some(found) => {
                let away = matches!(found, Err(Trouble::Away));
                let (title, detail) = if away { (tr("No answer"), tr("Spotify could not be reached.")) } else { (tr("This invitation is over"), tr("Ask for a new link.")) };
                state(ui, if away { Icon::Warning } else { Icon::Link }, title, detail, None);
                return false;
            }
        };
        // Those who are in it lie over each other like cards.
        let (big, step, n) = (64., 46., b.people.len().min(5));
        let mut x = a.center().x - (big + step * n.saturating_sub(1) as f32) * 0.5;
        let age = ui.ctx.time - o.came;
        for (i, p) in b.people.iter().take(n).enumerate() {
            let t = comes(ui, age, i * 2);
            let old = ui.opacity;
            ui.opacity *= t.clamp(0., 1.);
            self.cover(ui, rect(x - 14. * (1. - t), a.top() + 8., big, big), &p.picture, true, Icon::User);
            ui.opacity = old;
            x += step
        }
        let names = b.people.iter().map(|p| p.name.as_str()).take(4).collect::<Vec<_>>().join(", ");
        let title = if b.title.is_empty() { &names } else { &b.title };
        center_snug(ui, rect(a.left(), a.top() + 86., a.width(), 26.), title, 18., Weight::Bold, text_color());
        center_snug(ui, rect(a.left(), a.top() + 114., a.width(), 20.), if b.about.is_empty() || b.title.is_empty() { &names } else { &b.about }, 13.5, Weight::Regular, MUTED);
        let said = match b.state {
            BlendState::Joined => Some(tr("You are in this Blend already.")),
            BlendState::Full => Some(tr("This Blend is full.")),
            _ => None,
        };
        if let Some(said) = said {
            let y = if b.list.is_some() { 74. } else { 40. };
            center_snug(ui, rect(a.left(), a.bottom() - y, a.width(), 22.), said, 13.5, Weight::Medium, muted_color())
        } else if let Some(e) = o.trouble {
            did_not_work(ui, e)
        }
        let (id, list) = (id.clone(), b.list.clone());
        let join = (b.state == BlendState::Open && o.trouble != Some(Trouble::Refused)).then(|| tr("Join"));
        match answers(ui, o, list.is_some().then(|| tr("Open playlist")), join) {
            [true, _] => {
                (o.joining, o.trouble) = (true, None);
                self.jobs.join(None, id);
                false
            }
            [_, true] => {
                self.go(Route::item(&list.unwrap_or_default()));
                true
            }
            _ => false,
        }
    }
}
/// The words and the two buttons at the end of an invitation. Returns which of them was pressed.
fn answers(ui: &mut Ui, o: &Open, look: Option<&str>, join: Option<&str>) -> [bool; 2] {
    let a = ui.available();
    let foot = rect(a.left(), a.bottom() - 38., a.width(), 38.);
    let (mut x, mut out) = (foot.right(), [false; 2]);
    if o.joining {
        spinner(ui, vec2(foot.right() - 24., foot.center().y), 0.9);
        return out;
    }
    for (n, (label, on)) in [(join, true), (look, false)].into_iter().enumerate() {
        let Some(label) = label else { continue };
        let w = button_width(ui, label, 14., 40., 96.);
        x -= w;
        out[n] = pill(ui, ("invitation", n), rect(x, foot.top(), w, 38.), label, None, on);
        x -= 10.
    }
    out
}
/// Why it did not work, above the buttons.
fn did_not_work(ui: &mut Ui, trouble: Trouble) {
    let a = ui.available();
    let said = if trouble == Trouble::Away { tr("Spotify could not be reached.") } else { tr("This invitation is over. Ask for a new link.") };
    text(ui, rect(a.left(), a.bottom() - 74., a.width(), 22.), said, 13.5, Weight::Medium, text_color())
}
/// A card with what a link does and the button that copies it. Returns whether that was pressed.
fn link_card(ui: &mut Ui, link: &Link, title: &str, detail: &str) -> bool {
    let a = row(ui, CARD);
    surface(ui, a, if css::spotify() { 8. } else { 16. }, 0.);
    let there = ui.ctx.animate_bool(ui.make_id("link-there"), matches!(link, Link::There(_)), Tuning::SMOOTH).clamp(0., 1.);
    let labels = [tr("Copy link"), tr("Copy again")];
    let w = labels.map(|l| button_width(ui, l, 14., 54., 110.)).into_iter().fold(0., f32::max);
    let b = rect(a.right() - w - 16., a.center().y - 19., w, 38.);
    let room = b.left() - a.left() - 32.;
    let l = clamp(ui, title, 14., Weight::Semibold, room, 2);
    let top = a.center().y - (l.size.y + 20.) * 0.5;
    ui.painter().text(vec2(a.left() + 16., top), &l, text_color());
    let line = rect(a.left() + 16., top + l.size.y + 2., room, 18.);
    let old = ui.opacity;
    for (said, t) in [(detail, 1. - 2. * there), (if let Link::There(link) = link { link.trim_start_matches("https://") } else { "" }, 2. * there - 1.)] {
        if t > 0.01 && !said.is_empty() {
            ui.opacity = old * t;
            text_snug(ui, line, said, 12.5, Weight::Regular, MUTED)
        }
    }
    ui.opacity = old;
    if *link == Link::Asked {
        spinner(ui, b.center(), 0.9);
        return false;
    }
    let on = matches!(link, Link::There(_));
    pill(ui, "copy-invitation", b, labels[on as usize], Some(if on { Icon::Check } else { Icon::Link }), !on)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_is_as_tall_as_its_people_need() {
        let mut o = Open::new(About::List { uri: "spotify:playlist:a".into(), name: "Road".into(), own: true }, 0.);
        let one = o.head().2;
        o.take_people((0..3).map(|n| Person { username: n.to_string(), ..Default::default() }).collect());
        assert_eq!(o.head().2, one + 2. * LINE);
        o.people.as_mut().unwrap()[1].gone = Some(1.);
        assert_eq!(o.head().2, one + LINE, "whoever is out needs no line");
        o.take_people((0..90).map(|n| Person { username: n.to_string(), ..Default::default() }).collect());
        assert_eq!(o.head().2, 600.);
        assert_eq!(o.head().1, "Road");
    }
}
