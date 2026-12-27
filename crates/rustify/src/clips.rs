//! Songs on the clipboard. They go there as links, one below the other, so that other programs know what they are,
//! and any text with such links in it can be pasted into a playlist.
use super::*;
use rust_glass::geometry::{lerp, smoothstep};
use std::sync::Arc;

/// How long the rows are lit whose songs were copied, in seconds.
const LIT: f64 = 0.8;
/// How long the text of the clipboard is waited for.
const WAITS: f64 = 1.;

#[derive(Default)]
pub struct Clips {
    /// What was copied here last. Pasted songs that are among them do not have to be looked up.
    songs: Vec<Track>,
    /// The rows that are lit, and since when.
    lit: Option<(HashSet<String>, f64)>,
    /// The playlist that the text of the clipboard goes to, and when it was asked for.
    asked: Option<(String, f64)>,
    /// The playlist whose page goes to the first song that comes in.
    lands: Option<String>,
}

/// The songs and episodes that `text` has links to, in their order. They may stand in lines, between other words
/// or in the columns of a table.
pub fn links(text: &str) -> Vec<String> {
    text.split(|c: char| c.is_whitespace() || c.is_control() || "\"'<>()[]{},;|".contains(c))
        .filter(|w| w.contains("spotify"))
        .filter_map(|w| match Route::link(&w.trim_end_matches(['.', '!']).replacen("http://", "https://", 1))? {
            Route::Item(uri, _) if changes::likeable(&Track { uri: uri.clone(), ..Default::default() }) => Some(uri),
            _ => None,
        })
        .collect()
}
/// How much of its light a copied row has after `age` seconds.
fn light(age: f32) -> f32 {
    smoothstep(0., 0.1, age) * (1. - smoothstep(0.3, LIT as f32, age))
}
/// The artists and the title of these songs, one below the other.
fn names(songs: &[Track]) -> String {
    songs.iter().map(|t| if t.artist_names.is_empty() { t.title.clone() } else { format!("{} – {}", t.artist_names, t.title) }).collect::<Vec<_>>().join("\n")
}

impl Jobs {
    /// The songs with these addresses in their order, as far as Spotify knows them. Those in `known` are not asked for.
    pub async fn songs(&self, uris: Vec<String>, mut known: HashMap<String, Track>) -> Vec<Track> {
        let mut seen = HashSet::new();
        let missing: Vec<String> = uris.iter().filter(|u| !known.contains_key(*u) && seen.insert(u.as_str())).cloned().collect();
        #[cfg(feature = "lab")]
        if lab::fixture::active() {
            tokio::time::sleep(lab::fixture::LATENCY).await;
            known.extend(lab::fixture::all_tracks().into_iter().filter(|t| missing.contains(&t.uri)).map(|t| (t.uri.clone(), t)));
            return uris.iter().filter_map(|u| known.get(u).cloned()).collect();
        }
        let (tracks, episodes): (Vec<String>, Vec<String>) = missing.into_iter().partition(|u| u.starts_with("spotify:track:"));
        let came = load_tracks(&self.api, &tracks).await;
        // What cannot be found comes without a length.
        known.extend(tracks.into_iter().zip(came).filter(|(_, t)| t.duration_ms > 0));
        let pf = Pathfinder::new(self.api.clone());
        for uri in episodes {
            if let Ok(e) = podcast::load_episode(&pf, &uri).await {
                known.insert(uri, e.as_track());
            }
        }
        uris.iter().filter_map(|u| known.get(u).cloned()).collect()
    }
}
impl Desk {
    /// Puts links to these songs on the clipboard. Returns whether there were some.
    pub fn copy_songs(&mut self, ctx: &mut Context, mut songs: Vec<Track>, tells: bool) -> bool {
        songs.retain(changes::likeable);
        if songs.is_empty() {
            ctx.toast(Some(Icon::Info), tr("Only songs from Spotify have a link"));
            return false;
        }
        let links: Vec<String> = songs.iter().map(|t| menus::web_link(&t.uri)).collect();
        ctx.copy_text(links.join("\n"));
        if tells && songs.len() == 1 {
            ctx.toast(Some(Icon::Copy), tr("Link copied"))
        } else if tells {
            ctx.toast(Some(Icon::Copy), &tf("{count} links copied", &[("count", &songs.len().to_string())]))
        }
        self.v.clips.lit = Some((songs.iter().map(|t| t.uri.clone()).collect(), ctx.time));
        self.v.clips.songs = songs;
        ctx.request_repaint();
        true
    }
    /// The same with their names, for a message or a search somewhere else.
    pub fn copy_names(&mut self, ctx: &mut Context, songs: &[Track]) {
        ctx.copy_text(names(songs));
        ctx.toast(Some(Icon::Copy), tr("Artist and title copied"))
    }
    /// How many songs were copied here, which a menu can offer to paste.
    pub fn copied(&self) -> usize {
        self.v.clips.songs.len()
    }
    /// What the list `uri` is called, if the listener can add songs to it.
    fn takes_songs(&self, uri: &str) -> Option<String> {
        if pages::is_liked(uri) {
            return Some(tr("Liked Songs").into());
        }
        if let Some(Page::List(l)) = self.pages.get(&Route::item(uri)).map(AsRef::as_ref) {
            return (l.owner == "You").then(|| l.title.clone());
        }
        self.library().iter().find(|i| i.uri == uri && i.kind == LibraryKind::Playlist && i.subtitle == "You").map(|i| i.name.clone())
    }
    /// Adds the songs on the clipboard to the playlist that is open.
    pub fn paste_here(&mut self, ctx: &mut Context) {
        let uri = self.route.uri().to_owned();
        match ctx.input.take_paste() {
            Some(text) => self.paste_text(ctx, &uri, &text),
            None => self.ask_paste(ctx, uri),
        }
    }
    /// Adds what is on the clipboard to the playlist `uri` once the system has told what that is.
    pub fn ask_paste(&mut self, ctx: &mut Context, uri: String) {
        self.v.clips.asked = Some((uri, ctx.time));
        ctx.paste_text();
        ctx.request_repaint()
    }
    /// Takes the text that was asked for, before any field could.
    pub fn pasted(&mut self, ctx: &mut Context) {
        let Some((uri, at)) = self.v.clips.asked.take() else { return };
        match ctx.input.take_paste() {
            Some(text) => self.paste_text(ctx, &uri, &text),
            None if ctx.time - at < WAITS => {
                self.v.clips.asked = Some((uri, at));
                ctx.request_repaint()
            }
            None => (),
        }
    }
    fn paste_text(&mut self, ctx: &mut Context, uri: &str, text: &str) {
        let links = links(text);
        let Some(name) = self.takes_songs(uri) else {
            // Whatever else is on the clipboard was not meant for a playlist.
            if !links.is_empty() {
                ctx.toast(Some(Icon::Info), tr("Open one of your playlists to paste songs there"))
            }
            return;
        };
        if links.is_empty() {
            return ctx.toast(Some(Icon::Info), tr("There are no links to songs on the clipboard"));
        }
        let mut known: HashMap<&str, &Track> = HashMap::new();
        for page in self.pages.values() {
            if let Page::List(PlaylistPage { tracks, .. }) | Page::Album(AlbumPage { tracks, .. }) = page.as_ref() {
                known.extend(tracks.iter().map(|t| (t.uri.as_str(), t)))
            }
        }
        known.extend(self.v.clips.songs.iter().map(|t| (t.uri.as_str(), t)));
        let found: Vec<Track> = links.iter().filter_map(|u| known.get(u.as_str())).map(|t| (*t).clone()).collect();
        if found.len() == links.len() {
            return self.paste_songs(ctx, uri, &name, found);
        }
        ctx.toast(Some(Icon::Clock), tr("Looking up the songs…"));
        let (jobs, uri) = (self.jobs.clone(), uri.to_owned());
        let known: HashMap<String, Track> = found.into_iter().map(|t| (t.uri.clone(), t)).collect();
        tokio::spawn(async move {
            let songs = jobs.songs(links, known).await;
            jobs.send(Event::Care(care::News::Pasted(uri, name, songs)))
        });
    }
    /// Adds these songs to one of the listener's own lists. The page goes to them if it is open.
    pub fn paste_songs(&mut self, ctx: &mut Context, uri: &str, name: &str, mut songs: Vec<Track>) {
        if songs.is_empty() {
            return ctx.toast(Some(Icon::Warning), tr("Spotify does not know these songs"));
        }
        self.v.clips.lands = Some(uri.to_owned());
        if !pages::is_liked(uri) {
            return self.add_songs(ctx, uri, name, songs.into());
        }
        let mut seen = HashSet::new();
        songs.retain(|t| !self.saved(&t.uri) && seen.insert(t.uri.clone()));
        if songs.is_empty() {
            return ctx.toast(Some(Icon::Info), tr("Already in Liked Songs"));
        }
        self.change(ctx, changes::Change::Likes(songs.into(), true))
    }
    /// Goes to the first of the songs that come with an edit, if they were pasted into the list that is open.
    pub fn go_to_pasted(&mut self, ctx: &mut Context, c: &changes::Change) {
        let (uri, songs, near) = match c {
            changes::Change::Add(u, ts) => (u.as_str(), ts, usize::MAX),
            changes::Change::Likes(ts, true) => (LIKED, ts, 0),
            _ => return,
        };
        if self.v.clips.lands.take_if(|to| to == uri).is_some() && self.route.uri() == uri {
            if let Some((first, more)) = songs.split_first() {
                self.jump_to(ctx, first.uri.clone(), near);
                // The one it goes to is lit by itself, and the others with it.
                self.v.clips.lit = Some((more.iter().map(|t| t.uri.clone()).collect(), ctx.time + 0.25))
            }
        }
    }
    /// The light that goes over the row of a copied song at `b`.
    pub fn clip_light(&mut self, ui: &mut Ui, t: &Track, b: Rect, round: f32) {
        let Some((songs, since)) = &self.v.clips.lit else { return };
        let age = ui.ctx.time - since;
        if age > LIT {
            self.v.clips.lit = None;
            return;
        }
        if self.v.rendering_old || !songs.contains(&t.uri) {
            return;
        }
        ui.ctx.request_repaint();
        let k = light(age as f32);
        if css::spotify() {
            return ui.painter().fill(b, round, Color::white(0.16 * k));
        }
        let color = accent_color();
        if css::apple() {
            return ui.painter().fill(b, round, color.fade(0.26 * k));
        }
        // The glass around it closes on the row, as if it were picked up.
        let wide = if ui.ctx.theme.reduce_motion { 0. } else { lerp(6., 0., smoothstep(0., 0.3, age as f32)) };
        let a = b.expand2(vec2(wide, wide * 0.4));
        let mut p = ui.painter();
        p.fill(a, round + wide * 0.4, color.fade(0.16 * k));
        p.stroke(a, round + wide * 0.4, 1., color.lerp(WHITE, 0.4).fade(0.55 * k))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_to_songs_are_found_in_any_text() {
        let text = "https://open.spotify.com/track/oda0?si=abc\r\nspotify:track:oda1\n\n\"Name\",\"https://open.spotify.com/intl-de/track/oda2\",3:05\nLook at http://open.spotify.com/episode/pod3!";
        assert_eq!(links(text), ["spotify:track:oda0", "spotify:track:oda1", "spotify:track:oda2", "spotify:episode:pod3"]);
        assert_eq!(links("spotify:track:a spotify:track:a").len(), 2, "a list may have a song twice");
        for other in ["", "hello", "https://open.spotify.com/album/oda", "https://example.com/track/oda0", "spotify:local:a:b:c:1", "spotify:track:"] {
            assert!(links(other).is_empty(), "{other}")
        }
    }
    #[test]
    fn names_are_lines_of_artist_and_title() {
        let song = |artist: &str, title: &str| Track { artist_names: artist.into(), title: title.into(), ..Default::default() };
        assert_eq!(names(&[song("Mira, Oda", "Rain"), song("", "Noise")]), "Mira, Oda – Rain\nNoise");
    }
}
