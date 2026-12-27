//! Songs that are added to a playlist which has them already. Nobody finds that out in a list of five hundred,
//! so the listener is asked first.
use super::*;
use std::sync::Arc;

/// How long the songs of a playlist are waited for that is not loaded, in seconds. After that it is as if none of
/// them were there.
const WAITS: f64 = 8.;

/// Songs that are to be added to a playlist.
#[derive(Clone)]
pub struct Adding {
    pub uri: String,
    /// What the playlist is called.
    pub name: String,
    pub tracks: Arc<[Track]>,
    /// Those of them that it does not have.
    pub new: Arc<[Track]>,
    since: f64,
}
/// Those of `tracks` that are not among the songs `there`.
fn new_ones(tracks: &[Track], there: &[Track]) -> Vec<Track> {
    let known: HashSet<&str> = there.iter().map(|t| t.uri.as_str()).collect();
    tracks.iter().filter(|t| !known.contains(t.uri.as_str())).cloned().collect()
}
impl Adding {
    /// What the question about them says.
    pub fn told(&self) -> String {
        let name = ("name", self.name.as_str());
        match &self.tracks[..] {
            [t] => tf("“{title}” is already in “{name}”.", &[("title", &ellipsize(&t.title, 60)), name]),
            _ if self.new.is_empty() => tf("These songs are already in “{name}”.", &[name]),
            _ => tf("Some of these songs are already in “{name}”.", &[name]),
        }
    }
}
impl Desk {
    /// Whether the playlist `uri` has some of these songs, as far as that is known.
    pub fn has_songs(&self, uri: &str, tracks: &[Track]) -> bool {
        match self.pages.get(&Route::item(uri)).map(AsRef::as_ref) {
            Some(Page::List(l)) => new_ones(tracks, &l.tracks).len() < tracks.len(),
            _ => false,
        }
    }
    /// Adds songs to the playlist `uri`, which is called `name`. If it has some of them, the listener is asked
    /// which ones are meant. One that was never opened is loaded for that.
    pub fn add_songs(&mut self, ctx: &mut Context, uri: &str, name: &str, tracks: Arc<[Track]>) {
        if self.v.adding.is_some() {
            return ctx.toast(Some(Icon::Clock), tr("Wait for the current edit to finish"));
        }
        let adding = Adding { uri: uri.into(), name: name.into(), new: tracks.clone(), tracks, since: ctx.time };
        // One that waits for another edit says so.
        if !self.edits_behind() && !self.can_edit(ctx) {
            return;
        }
        if self.edits_behind() {
            ctx.toast(Some(Icon::Clock), tr("Follows as soon as the playlist is updated"))
        }
        self.v.adding = Some(adding);
        self.add_when_known(ctx)
    }
    /// Goes on with the songs that wait for the page of their playlist.
    pub fn add_when_known(&mut self, ctx: &mut Context) {
        let Some(mut a) = self.v.adding.take() else { return };
        let route = Route::item(&a.uri);
        self.ensure(&route);
        // Another edit may have come in between.
        if self.pending.is_some() {
            self.v.adding = Some(a);
            return;
        }
        match self.pages.get(&route).map(AsRef::as_ref) {
            Some(Page::List(l)) => {
                a.new = new_ones(&a.tracks, &l.tracks).into();
                if a.new.len() < a.tracks.len() {
                    return self.popup(ctx, menus::Menu::Again(Box::new(a)));
                }
            }
            _ if ctx.time - a.since < WAITS && !self.errors.contains_key(&route) => {
                self.v.adding = Some(a);
                return ctx.request_repaint_after(Duration::from_millis(60));
            }
            _ => (),
        }
        self.change(ctx, changes::Change::Add(a.uri, a.tracks))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn songs(s: &str) -> Vec<Track> {
        s.chars().map(|c| Track { uri: c.to_string(), ..Default::default() }).collect()
    }
    #[test]
    fn only_songs_that_are_not_there_are_new() {
        let new = |tracks: &str, there: &str| new_ones(&songs(tracks), &songs(there)).iter().map(|t| t.uri.as_str()).collect::<String>();
        assert_eq!(new("abc", "xb"), "ac");
        assert_eq!(new("ab", "ab"), "");
        assert_eq!(new("aba", "c"), "aba", "an album may have a song twice");
    }
}
