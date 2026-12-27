//! Playlists that were made by asking DJ. What was asked for stays with them, can be changed on their page, and a press
//! asks for it again.
use super::*;
use changes::Change;
use rustify_core::dj as dj_core;
use serde::{Deserialize, Serialize};

/// So many songs a playlist has at least after it was asked for again, as far as DJ goes on.
const LEAST: usize = 20;
/// How often DJ is asked for more of the same.
const PAGES: usize = 4;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prompted {
    /// What DJ was asked for. It is empty where DJ picked by itself.
    text: String,
    /// When that was, in seconds since 1970.
    at: u64,
}
#[derive(Default)]
pub struct Prompts {
    /// Songs on their way into a new playlist, and what was asked for.
    makes: Option<(Arc<[Track]>, String)>,
    /// The playlist for which DJ is asked again.
    asks: Option<(String, Arc<[Track]>)>,
    /// Its new songs, which wait for another edit to be saved.
    ready: Option<(String, Vec<Track>, Arc<[Track]>)>,
    /// What is written on a page: the address of the playlist and the text.
    draft: (String, String),
    /// The keyboard was in it in the last frame. Enter takes it out.
    writes: bool,
    /// A request that was taken off its playlist, for whoever wants it back.
    gone: Option<(u64, String, Prompted)>,
}
impl Prompts {
    /// The number that brings the last request back.
    pub fn gone(&self) -> Option<u64> {
        self.gone.as_ref().map(|g| g.0)
    }
}
fn now() -> u64 {
    session::now_ms() / 1000
}
/// What a playlist of these songs is called at first.
pub fn name_of(text: &str) -> String {
    let text = dj::shown(text);
    let mut letters = text.chars();
    match letters.next() {
        Some(c) => ellipsize(&(c.to_uppercase().collect::<String>() + letters.as_str()), 60),
        None => tr("DJ set").into(),
    }
}
/// Asks DJ for `text`, and for more of it until there are `many` songs.
async fn ask(api: ApiClient, market: String, text: String, many: usize) -> Result<Vec<Track>, &'static str> {
    let mut page = if text.is_empty() { dj_core::start(&api).await? } else { dj_core::request(&api, &market, &text).await? };
    let mut songs: Vec<Track> = Vec::new();
    for _ in 0..PAGES {
        for t in page.tracks.into_iter().filter(|t| t.narration.is_none()) {
            if !songs.iter().any(|s| s.uri == t.uri) {
                songs.push(t)
            }
        }
        let Some(next) = page.next.filter(|_| songs.len() < many) else { break };
        // What is there already is worth more than an error.
        match next.load(&api).await {
            Ok(more) => page = more,
            Err(_) => break,
        }
    }
    Ok(songs)
}
impl Desk {
    /// Asks for the name of a playlist with these songs, for which DJ was asked with `text`.
    pub fn make_prompted(&mut self, ctx: &mut Context, songs: Arc<[Track]>, text: String) {
        let name = name_of(&text);
        self.v.prompts.makes = Some((songs.clone(), text));
        self.new_list_of(ctx, songs, name)
    }
    /// Keeps what was asked for with the playlist, as soon as its songs are in it, and shows it.
    pub fn prompt_made(&mut self, c: &Change) {
        let Change::Add(uri, songs) = c else { return };
        let Some((_, text)) = self.v.prompts.makes.take_if(|m| Arc::ptr_eq(&m.0, songs)) else { return };
        self.extra.prompts.insert(uri.clone(), Prompted { text, at: now() });
        self.save();
        self.dj.saved_as(uri);
        self.dj_close();
        self.go(Route::item(uri))
    }
    fn refresh_prompted(&mut self, ctx: &mut Context, l: &PlaylistPage, text: String) {
        if self.v.prompts.asks.is_some() {
            return;
        }
        if !dj::fits(&text) {
            return ctx.toast(Some(Icon::Info), tr("Enter a request of up to 500 characters."));
        }
        self.v.prompts.asks = Some((l.uri.clone(), l.tracks.clone().into()));
        let (jobs, list, market) = (self.jobs.clone(), l.uri.clone(), self.v.market.clone());
        let many = l.tracks.len().clamp(LEAST, 100);
        tokio::spawn(async move {
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                tokio::time::sleep(lab::fixture::LATENCY * 4).await;
                let songs = Ok(lab::fixture::dj_set(!text.contains("again")));
                return jobs.send(Event::Care(care::News::Prompted(list, text, songs)));
            }
            let work = ask(jobs.api.clone(), market, text.clone(), many);
            let songs = tokio::time::timeout(Duration::from_secs(90), work).await.unwrap_or(Err("Spotify DJ timed out. Try again."));
            jobs.send(Event::Care(care::News::Prompted(list, text, songs)));
            tray::wake()
        });
    }
    pub fn prompt_answered(&mut self, ctx: &mut Context, list: String, text: String, songs: Result<Vec<Track>, &'static str>) {
        let from = self.v.prompts.asks.take().map_or_else(|| Vec::new().into(), |a| a.1);
        let songs: Vec<Track> = match songs {
            Ok(s) => s.into_iter().filter(|t| !self.track_blocked(t) && !self.is_ai_song(t)).collect(),
            Err(e) => {
                if e == dj_core::UNAVAILABLE {
                    self.set_dj_access(false)
                }
                return ctx.toast(Some(Icon::Warning), tr(e));
            }
        };
        if songs.is_empty() {
            return ctx.toast(Some(Icon::Info), tr("DJ found no playable tracks."));
        }
        // Taken off its playlist meanwhile, it was not meant to be kept.
        let Some(p) = self.extra.prompts.get_mut(&list) else { return };
        *p = Prompted { text, at: now() };
        self.save();
        let same = matches!(self.pages.get(&Route::item(&list)).map(AsRef::as_ref), Some(Page::List(l)) if l.tracks.iter().map(|t| &t.uri).eq(songs.iter().map(|t| &t.uri)));
        if same {
            return ctx.toast(Some(Icon::Check), tr("DJ picked the same songs again."));
        }
        self.v.prompts.ready = Some((list, songs, from))
    }
    /// Puts new songs into their playlist when nothing else is being saved.
    pub fn prompt_tick(&mut self, ctx: &mut Context) {
        if self.pending.is_none() {
            if let Some((list, songs, from)) = self.v.prompts.ready.take() {
                self.change(ctx, Change::Put(list, songs.into(), from, tr("Playlist refreshed")))
            }
        }
    }
    /// Brings a request back that was taken off its playlist, see [`Self::undo_note`].
    pub fn undo_forget(&mut self, ctx: &mut Context, number: Option<u64>) -> bool {
        let Some(n) = self.v.prompts.gone.as_ref().map(|g| g.0) else { return false };
        let last = self.pending.is_none() && self.last_deed() == Some(n);
        if !number.map_or(last, |x| x == n) {
            return false;
        }
        if let Some((_, list, p)) = self.v.prompts.gone.take() {
            self.extra.prompts.insert(list, p);
            self.save()
        }
        ctx.close_toast(n);
        true
    }
    /// The line above the songs of a playlist that says what DJ was asked for, and asks again.
    pub fn prompt_line(&mut self, ui: &mut Ui, l: &PlaylistPage) {
        // An account without DJ has nobody to ask.
        let Some(p) = self.extra.prompts.get(&l.uri).filter(|_| self.dj_access == Some(true)).cloned() else { return };
        let was = dj::shown(&p.text);
        if self.v.prompts.draft.0 != l.uri {
            self.v.prompts.draft = (l.uri.clone(), was.to_owned())
        }
        let asks = self.v.prompts.asks.as_ref().is_some_and(|a| a.0 == l.uri);
        let a = row(ui, 60.);
        let (corner, face) = match css::skin() {
            Skin::Glass => (18., Color::white(0.065)),
            Skin::Spotify => (8., Color::white(0.07)),
            Skin::Apple => (10., Color::white(0.055)),
        };
        ui.painter().fill(a, corner, face);
        // While DJ picks the line has a light that breathes.
        let busy = ui.ctx.animate_bool(ui.make_id("prompt-busy"), asks, Tuning::SMOOTH).clamp(0., 1.);
        if busy > 0.01 && !ui.ctx.theme.reduce_motion {
            let wave = 0.5 - 0.5 * (ui.ctx.time as f32 * 2.6).cos();
            ui.painter().fill(a, corner, accent_color().fade((0.05 + 0.09 * wave) * busy));
            ui.ctx.request_repaint_after(Duration::from_millis(33))
        }
        let spot = vec2(a.left() + 26., a.center().y);
        if asks {
            sized_spinner(ui, spot, 0.9, 7.)
        } else {
            ui.painter().icon(spot, 19., Icon::Sparkles, accent_color())
        }
        let close = sub(a, a.width() - 40., 15., 30., 30.);
        let label = if asks { tr("Refreshing…") } else { tr("Refresh now") };
        // As wide in both cases, so that nothing moves.
        let w = [tr("Refreshing…"), tr("Refresh now")].map(|s| button_width(ui, s, 13.5, 52., 100.));
        let w = if a.width() > 430. { w[0].max(w[1]) } else { 36. };
        let b = sub(a, a.width() - 48. - w, 12., w, 36.);
        // The field has some room in front of its words.
        let field = Rect { min: a.min + vec2(34., 6.), max: vec2(b.left() - 12., a.top() + 36.) };
        let enter = self.v.prompts.writes && !asks && ui.ctx.input.key(Key::Enter) && ui.ctx.input.preedit.is_none();
        let enabled = ui.enabled;
        ui.enabled &= !asks;
        let usual = (ui.ctx.theme.control_height, ui.ctx.theme.body_size);
        (ui.ctx.theme.control_height, ui.ctx.theme.body_size) = (field.height(), 14.5);
        let r = ui.in_rect("prompt", field, |ui| ui.add(TextEdit::new(&mut self.v.prompts.draft.1).hint(tr("Let DJ pick")).width(field.width()).plain()));
        (ui.ctx.theme.control_height, ui.ctx.theme.body_size) = usual;
        self.v.editing |= r.focused;
        self.v.prompts.writes = r.focused;
        let pressed = if w > 40. { pill(ui, "prompt-refresh", b, label, Some(Icon::Repeat), false) } else { icon(ui, "prompt-refresh", b, Icon::Repeat, label, false) };
        let forgets = icon(ui, "prompt-forget", close, Icon::Close, tr("Forget the request"), false);
        ui.enabled = enabled;
        let below = rect(field.left() + 14., a.top() + 33., field.width() - 14., 18.);
        text(ui, below, &tf("Picked by DJ on {date}", &[("date", &versions::when(p.at))]), 12.2, Weight::Regular, MUTED);
        if pressed || enter {
            let text = self.v.prompts.draft.1.trim();
            // The suggestions of the panel are asked for in English.
            let text = if text == was { p.text.clone() } else { text.to_owned() };
            self.refresh_prompted(ui.ctx, l, text)
        }
        if forgets {
            self.extra.prompts.remove(&l.uri);
            self.save();
            let n = self.v.undo_number;
            self.v.undo_number += 1;
            if let Some(old) = self.v.prompts.gone.replace((n, l.uri.clone(), p)) {
                ui.ctx.close_toast(old.0)
            }
            ui.ctx.toast_action(Some(Icon::Sparkles), tr("This is an ordinary playlist now"), tr("Undo"), n)
        }
        ui.space(12.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_playlist_is_called_what_was_asked_for() {
        assert_eq!(name_of("rainy sunday, no drums"), "Rainy sunday, no drums");
        assert_eq!(name_of(""), tr("DJ set"));
        assert!(name_of(&"long ".repeat(80)).chars().count() <= 61);
        assert!(dj::fits("") && dj::fits("Late night synthwave"));
        assert!(!dj::fits(&"x".repeat(501)) && !dj::fits("two\nlines"));
        let read: Prompted = serde_json::from_str(r#"{"text":"jazz"}"#).unwrap();
        assert_eq!((read.text.as_str(), read.at), ("jazz", 0))
    }
}
