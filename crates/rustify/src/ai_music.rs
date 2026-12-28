//! Artists that make their music with AI are left out of what Spotify finds and plays, if the listener wants that.
//! Which ones they are says a list that others keep by hand. A wrong entry harms somebody who makes real music, so
//! nothing here is hidden for good: what the listener likes or follows stays, and any artist can be allowed again.
use super::*;
use rustify_core::catalog::Suggestions;
use rustify_player::now_secs;

/// The list, one artist to a line. It is under CC BY 4.0, which asks for the name of who made it.
const LIST: &str = "https://raw.githubusercontent.com/gounetmusic/loved-music-ai-artists/main/ai-artists.csv";
const MADE_BY: &str = "loved.music";
const PAGE: &str = "https://loved.music";
/// With fewer artists than this it is not the list, but the page of an error.
const LEAST: usize = 100;
/// Seconds until it is loaded again, and until the next try when that failed.
const DAY: u64 = 86_400;
const RETRY: u64 = 3_600;
pub const SETTING: &str = "Hide AI-generated music";

/// The list, and when it was loaded, in seconds since 1970.
pub struct List {
    artists: HashSet<String>,
    at: u64,
}
#[derive(Default)]
pub struct AiMusic {
    /// Everybody on the list, by URI. Empty until it is there.
    listed: Arc<HashSet<String>>,
    /// Those of them that stay, because the listener allowed them, follows them or likes a song of theirs.
    spared: Arc<HashSet<String>>,
    /// What the spared ones were read from: how many are allowed, the library, the likes and the list.
    from: (usize, usize, (usize, usize), usize),
    at: u64,
    /// When it is asked for next.
    next: u64,
    loading: bool,
    failed: bool,
    /// How many results of a search are hidden, and the searches that show them all the same.
    hidden: HashMap<Route, usize>,
    shown: HashSet<Route>,
}

impl AiMusic {
    /// Counts what was taken out of the results of this search.
    pub fn hide(&mut self, r: &Route, gone: usize) {
        if gone > 0 {
            *self.hidden.entry(r.clone()).or_default() += gone
        }
    }
}

/// The artists of the file: a name and the ID of Spotify in each line.
fn read(bytes: &[u8]) -> Option<HashSet<String>> {
    let id = |line: &str| {
        let id = line.rsplit(',').next()?.trim().trim_matches('"');
        (id.len() == 22 && id.bytes().all(|b| b.is_ascii_alphanumeric())).then(|| format!("spotify:artist:{id}"))
    };
    let artists: HashSet<String> = String::from_utf8_lossy(bytes).lines().filter_map(id).collect();
    (artists.len() >= LEAST).then_some(artists)
}
fn file() -> PathBuf {
    user_data::data_dir().join("ai-artists.csv")
}
/// The copy of the last time.
fn copy() -> Option<List> {
    let at = std::fs::metadata(file()).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Some(List { artists: read(&std::fs::read(file()).ok()?)?, at })
}

impl Jobs {
    /// Gets the list, first the copy of it that is here.
    pub fn ai_list(&self) {
        let j = self.clone();
        tokio::spawn(async move {
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                let artists = lab::fixture::ai_artists();
                return j.send(Event::AiList(artists.map(|a| List { artists: a, at: now_secs() })));
            }
            let kept = tokio::task::spawn_blocking(copy).await.ok().flatten();
            if let Some(kept) = kept {
                let new = now_secs().saturating_sub(kept.at) < DAY;
                j.send(Event::AiList(Some(kept)));
                if new {
                    return;
                }
            }
            let bytes = worker::in_time(j.api.get_public_bytes(LIST, &[("User-Agent", "Rustify")])).await;
            let found = bytes.and_then(|b| read(&b).map(|a| (a, b)));
            j.send(Event::AiList(found.map(|(artists, bytes)| {
                _ = user_data::write_settings(&file(), &bytes);
                List { artists, at: now_secs() }
            })))
        });
    }
}

impl Desk {
    /// Whether this artist is on the list and nothing speaks for them.
    pub fn hides_ai(&self, artist: &str) -> bool {
        self.extra.hide_ai && self.v.ai.listed.contains(artist) && !self.v.ai.spared.contains(artist)
    }
    /// The same for the first artist of a song that nobody asked for by name.
    pub fn is_ai_song(&self, t: &Track) -> bool {
        t.artists.first().is_some_and(|a| self.hides_ai(&a.uri))
    }
    /// The artists on the list and those of them that are spared, for the player.
    pub fn ai_rules(&self) -> (Arc<HashSet<String>>, Arc<HashSet<String>>) {
        if self.extra.hide_ai { (self.v.ai.listed.clone(), self.v.ai.spared.clone()) } else { Default::default() }
    }
    pub fn took_ai_list(&mut self, list: Option<List>) {
        let ai = &mut self.v.ai;
        (ai.loading, ai.failed) = (false, list.is_none());
        ai.next = now_secs() + RETRY;
        if let Some(list) = list {
            // An old copy came first, and the new list is on its way.
            ai.loading = now_secs().saturating_sub(list.at) >= DAY;
            ai.at = list.at;
            ai.next = ai.next.max(list.at + DAY);
            if *ai.listed != list.artists {
                ai.listed = Arc::new(list.artists)
            }
        }
    }
    /// Loads the list when it is time to, and keeps up with who is spared. Without the setting nothing is loaded.
    pub fn follow_ai(&mut self) {
        if !self.extra.hide_ai {
            if !self.v.ai.listed.is_empty() {
                self.v.ai = AiMusic::default();
                self.search_again()
            }
            return;
        }
        if !self.v.ai.loading && now_secs() >= self.v.ai.next {
            self.v.ai.loading = true;
            self.jobs.ai_list()
        }
        if self.v.ai.listed.is_empty() {
            return;
        }
        // Who made the liked songs is only known from their page.
        let liked = Route::item(LIKED);
        if !self.pages.contains_key(&liked) {
            self.ensure(&liked)
        }
        let address = |r: &Route| self.pages.get(r).map_or(0, |p| Arc::as_ptr(p) as usize);
        let from = (self.extra.ai_allowed.len(), address(&Route::library()), (self.likes.len(), address(&liked)), Arc::as_ptr(&self.v.ai.listed) as usize);
        // Liked songs that are only gone from memory for a moment are still liked.
        if from == self.v.ai.from || from.2 .1 == 0 && self.v.ai.from.2 .1 != 0 {
            return;
        }
        let listed = self.v.ai.listed.clone();
        let mut spared: HashSet<String> = self.extra.ai_allowed.iter().filter(|a| listed.contains(*a)).cloned().collect();
        spared.extend(self.library().iter().filter(|i| i.kind == LibraryKind::Artist && listed.contains(&i.uri)).map(|i| i.uri.clone()));
        if let Some(Page::List(l)) = self.pages.get(&liked).map(AsRef::as_ref) {
            let by = l.tracks.iter().filter(|t| self.likes.contains(&t.uri)).filter_map(|t| t.artists.first());
            spared.extend(by.filter(|a| listed.contains(&a.uri)).map(|a| a.uri.clone()))
        }
        let back = spared.difference(&self.v.ai.spared).next().is_some();
        self.v.ai.from = from;
        if spared != *self.v.ai.spared {
            self.v.ai.spared = Arc::new(spared)
        }
        if back {
            self.search_again()
        }
        self.hide_in_pages()
    }
    /// Pages that something was taken out of are loaded again when they are opened next.
    fn search_again(&mut self) {
        self.v.ai.hidden.clear();
        let now = self.route.clone();
        self.pages.retain(|r, _| *r == now || !matches!(r, Route::Home(_) | Route::Search(_)));
        if matches!(now, Route::Home(_) | Route::Search(_)) && self.pages.remove(&now).is_some() {
            self.reload(now)
        }
    }
    /// Takes the artists out of the pages that are there already.
    fn hide_in_pages(&mut self) {
        let routes: Vec<Route> = self.pages.iter().filter(|(_, p)| matches!(p.as_ref(), Page::Home(_) | Page::Search(_))).map(|(r, _)| r.clone()).collect();
        for r in routes {
            let Some(p) = self.pages.get(&r).cloned() else { continue };
            let p = self.without_ai(&r, p);
            self.pages.insert(r, p);
        }
    }
    /// A page that has just come, without them.
    pub fn new_page_without_ai(&mut self, r: &Route, p: Arc<Page>) -> Arc<Page> {
        self.v.ai.hidden.remove(r);
        self.without_ai(r, p)
    }
    fn without_ai(&mut self, r: &Route, p: Arc<Page>) -> Arc<Page> {
        if !self.extra.hide_ai || self.v.ai.listed.is_empty() || self.v.ai.shown.contains(r) || !matches!(p.as_ref(), Page::Home(_) | Page::Search(_)) {
            return p;
        }
        let mut p = p;
        let mut gone = 0;
        match Arc::make_mut(&mut p) {
            Page::Home(h) => {
                let makers = std::mem::take(&mut h.makers);
                for s in h.sections.iter_mut().filter(|s| !s.recent) {
                    s.cards.retain(|c| !self.card_by_ai(c, &makers))
                }
                h.sections.retain(|s| !s.cards.is_empty());
                h.makers = makers
            }
            Page::Search(s) => gone = self.search_without_ai(s),
            _ => (),
        }
        self.v.ai.hide(r, gone);
        p
    }
    /// One more part of a search that is open.
    pub fn more_without_ai(&self, r: &Route, more: &mut SearchData) -> usize {
        if self.extra.hide_ai && !self.v.ai.shown.contains(r) { self.search_without_ai(more) } else { 0 }
    }
    pub fn suggestions_without_ai(&self, found: &mut Suggestions) {
        found.items.retain(|(i, _)| !self.hides_ai(&i.uri) && !i.artists.first().is_some_and(|a| self.hides_ai(&a.uri)))
    }
    fn song_by_ai(&self, t: &Track) -> bool {
        t.artists.first().is_some_and(|a| self.hides_ai(&a.uri))
    }
    fn card_by_ai(&self, c: &Card, makers: &HashMap<String, String>) -> bool {
        let by = self.hides_ai(&c.uri) || makers.get(&c.uri).is_some_and(|a| self.hides_ai(a)) || c.track.as_ref().is_some_and(|t| self.song_by_ai(t));
        // An album that is in the library stays, whoever made it.
        by && !self.saved(&c.uri)
    }
    fn search_without_ai(&self, s: &mut SearchData) -> usize {
        let count = |s: &SearchData| s.tracks.len() + s.albums.len() + s.artists.len();
        let before = count(s);
        s.tracks.retain(|t| !self.song_by_ai(t));
        s.artists.retain(|c| !self.hides_ai(&c.uri));
        let makers = std::mem::take(&mut s.makers);
        s.albums.retain(|c| !self.card_by_ai(c, &makers));
        // What Spotify thinks fits best is in one of the lists as well.
        if match &s.top {
            Some(TopResult::Card(c)) => self.card_by_ai(c, &makers),
            Some(TopResult::Track(t)) => self.song_by_ai(t),
            None => false,
        } {
            s.top = s.artists.first().cloned().map(TopResult::Card).or_else(|| s.tracks.first().cloned().map(TopResult::Track))
        }
        s.makers = makers;
        before - count(s)
    }

    /// Says above the results of a search how many are hidden, and shows them if the listener wants to.
    pub fn ai_results(&mut self, ui: &mut Ui, r: &Route) {
        let n = self.v.ai.hidden.get(r).copied().filter(|_| !self.v.rendering_old).unwrap_or(0);
        let id = ui.make_id(("ai-results", r));
        let t = ui.ctx.animate_bool(id, n > 0, motion::tune(Move::Panel, motion::SWIFT)).clamp(0., 1.);
        if t < 0.01 {
            return;
        }
        let a = row(ui, 32. * t);
        let before = ui.opacity;
        ui.opacity *= t;
        if n > 0 {
            let s = i18n::tn("{count} result is hidden as AI-generated", "{count} results are hidden as AI-generated", n as u64);
            let more = tr("Show");
            let more_w = ui.ctx.measure(more, 13., Weight::Semibold).x.ceil() + 1.;
            let w = (ui.ctx.measure(&s, 13., Weight::Medium).x.ceil() + 1.).min(a.width() - more_w - 12.);
            text(ui, sub(a, 0., 0., w, 22.), &s, 13., Weight::Medium, muted_color());
            if link_text_ex(ui, "ai-show", sub(a, w + 12., 0., more_w, 22.), more, 13., Weight::Semibold, text_color()).0 {
                self.v.ai.shown.insert(r.clone());
                self.v.ai.hidden.remove(r);
                self.reload(r.clone())
            }
        }
        ui.opacity = before
    }
    /// Says on the page of an artist that they are on the list, and lets the listener decide about them.
    pub fn ai_line(&mut self, ui: &mut Ui, uri: &str) {
        let listed = self.extra.hide_ai && self.v.ai.listed.contains(uri);
        let base = if css::spotify() { motion::SWIFT } else { Tuning::SMOOTH };
        let k = ui.ctx.animate_bool(Id::new(("ai-line", uri)), listed, motion::tune(Move::Panel, base)).clamp(0., 1.);
        if k < 0.01 {
            return;
        }
        let allowed = self.extra.ai_allowed.iter().any(|a| a == uri);
        let hidden = !self.v.ai.spared.contains(uri);
        let title = tf("On the list of AI-generated artists by {source}", &[("source", MADE_BY)]);
        let what = if hidden {
            tr("Hidden in search and on Home, and skipped in radio and playlists by others.")
        } else if allowed {
            tr("You allowed this artist, so nothing is hidden.")
        } else {
            tr("Not hidden, because you follow or like this artist.")
        };
        let button = if allowed { tr("Hide again") } else { tr("Allow this artist") };
        let whole = ui.available_width();
        let button_w = if hidden || allowed { button_width(ui, button, 14., 32., 96.) } else { 0. };
        // In a narrow window the button goes below the words.
        let below = button_w > 0. && whole < 520.;
        let words = whole - 16. - 46. - if below || button_w == 0. { 0. } else { button_w + 14. };
        let title = ui.layout_text(&title, &TextStyle::new(14.5).weight(Weight::Semibold).wrap(words));
        let what = ui.layout_text(what, &TextStyle::new(13.).wrap(words));
        let tall = title.size.y + what.size.y + 27. + if below { 44. } else { 0. };
        let line = row(ui, (tall + 14.) * k);
        let a = sub(line, 0., line.height() - tall, whole, tall);
        let (old, enabled) = (ui.opacity, ui.enabled);
        ui.opacity = old * ((k - 0.6) / 0.4).clamp(0., 1.);
        ui.enabled = enabled && listed;
        let round = if css::spotify() { 8. } else { 14. };
        let mut p = ui.painter();
        p.fill(a, round, css::active().surface_bg.unwrap_or_else(|| Color::white(0.07)));
        p.icon(vec2(a.left() + 24., a.top() + 12. + title.size.y * 0.5), 18., Icon::Sparkles, muted_color());
        p.text(vec2(a.left() + 46., a.top() + 11.), &title, text_color());
        p.text(vec2(a.left() + 46., a.top() + 15. + title.size.y), &what, muted_color());
        drop(p);
        if button_w > 0. {
            let b = if below { sub(a, 46., a.height() - 44., button_w, 32.) } else { sub(a, a.width() - button_w - 14., (a.height() - 32.) * 0.5, button_w, 32.) };
            if outline(ui, ("ai-allow", uri), b, button) {
                if allowed {
                    self.extra.ai_allowed.retain(|a| a != uri)
                } else {
                    self.extra.ai_allowed.push(uri.into())
                }
                self.save()
            }
        }
        (ui.opacity, ui.enabled) = (old, enabled);
        if css::apple() {
            // The shelves below have no room above their names there.
            ui.space(16. * k)
        }
    }
    /// The setting, with a word on where the list comes from.
    pub fn ai_settings(&mut self, ui: &mut Ui) {
        if self.setting_switch(ui, tr(SETTING), self.extra.hide_ai) {
            self.extra.hide_ai ^= true;
            self.save()
        }
        if !self.v.settings_query.trim().is_empty() {
            return;
        }
        let s = tr("Artists on a public list are left out of search and Home, and skipped in radio and playlists by others. Your own library stays as it is, and you can allow any artist again on their page.");
        ui.styled_text(s, TextStyle::new(14.).wrap(ui.available_width()), muted_color());
        let ai = &self.v.ai;
        let state = if !self.extra.hide_ai {
            String::new()
        } else if ai.listed.is_empty() {
            if ai.failed { tr("The list could not be loaded. Rustify tries again later.").into() } else { tr("Loading the list…").into() }
        } else {
            let day = pages::day(&stats::iso(stats::day_of(ai.at)), false);
            tf("{count} artists, as of {date}", &[("count", &format_count(ai.listed.len() as u64)), ("date", &day)])
        };
        let a = row(ui, 22.);
        let from = tf("List by {source}, CC BY 4.0", &[("source", MADE_BY)]);
        let w = (ui.ctx.measure(&from, 13., Weight::Semibold).x.ceil() + 1.).min(a.width());
        if link_text_ex(ui, "ai-source", sub(a, 0., 0., w, 22.), &from, 13., Weight::Semibold, muted_color()).0 {
            ui.ctx.host_commands.push(HostCommand::OpenUrl(PAGE.into()))
        }
        if a.width() - w > 90. {
            text(ui, sub(a, w + 12., 0., a.width() - w - 12., 22.), &state, 13., Weight::Regular, muted_color())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_ids_of_artists_are_read_from_the_list() {
        let id = |n: usize| format!("{n:0>22}");
        let mut lines = String::from("artist,id\r\n\"Bell, Book\",\"0000000000000000009999\"\r\nBroken,not-an-id\r\n\r\n");
        assert!(read(lines.as_bytes()).is_none(), "too few");
        (0..LEAST).for_each(|n| lines += &format!("Name {n},{}\r\n", id(n)));
        let artists = read(lines.as_bytes()).expect("a list");
        assert_eq!(artists.len(), LEAST + 1);
        assert!(artists.contains(&format!("spotify:artist:{}", id(7))) && artists.contains("spotify:artist:0000000000000000009999"));
        assert!(read(b"<html>404</html>").is_none());
    }
}
