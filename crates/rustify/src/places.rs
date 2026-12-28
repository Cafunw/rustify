//! Where every playlist and album was left. Its page offers to go on there, next to the usual Play that begins
//! with the first song.
use super::*;
use motion::Move;
use rustify_player::{RepeatMode, UpcomingSource};
use std::time::Instant;

/// How many lists are remembered.
pub const KEPT: usize = 100;
/// A list that somebody only looked into keeps the place it had.
const BRIEF: Duration = Duration::from_secs(20);
/// A list left so close to its beginning has no place.
const BEGUN: u64 = 45_000;
/// With so little left a song counts as over.
const OVER: u64 = 8_000;
/// As many of the next songs as the player tells of. With fewer it is known that the list ends.
const TOLD: usize = 64;
/// What the button of the message stands for that a place is forgotten. Changes count from 0.
pub const BACK: u64 = u64::MAX;
/// Height of the line, and the space over it.
const HIGH: f32 = 40.;
const ABOVE: f32 = 14.;

/// Where a list was left.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Place {
    pub list: String,
    pub song: String,
    /// Which song of the list it was, for one that has it twice.
    pub n: usize,
    pub ms: u64,
    /// Since 1970.
    pub at: u64,
}
/// The list that plays, and what its page shows of its place.
#[derive(Default)]
pub struct Here {
    list: String,
    since: Option<Instant>,
    /// What was offered last, which is still to be seen while it leaves.
    offered: Option<Place>,
    forgotten: Option<Place>,
}

/// Lists that are left and come back to. What is made up on the go has no place to come back to.
fn lasts(uri: &str) -> bool {
    uri == LIKED || uri == LIKED_SONGS_URI || uri.starts_with("spotify:playlist:") || uri.starts_with("spotify:album:")
}
fn put(places: &mut Vec<Place>, new: Place) {
    places.retain(|p| p.list != new.list);
    places.insert(0, new);
    places.truncate(KEPT)
}
/// What is to be remembered of the list that plays: a place, that there is none any more, or nothing new.
fn place_of(a: &PlayerState) -> Option<Option<Place>> {
    let song = a.now_playing.as_ref()?;
    let own = a.context_song == song.uri;
    let next = || a.upcoming.iter().find_map(|u| matches!(u.source, UpcomingSource::Context(_)).then_some(&u.track));
    let at = |song: &str, n: usize, ms: u64| Some(Place { list: a.context_uri.clone(), song: song.to_owned(), n, ms, at: session::now_ms() });
    let over = own && a.duration_ms > 0 && a.position_ms + OVER >= a.duration_ms;
    if !own || over {
        // Songs of the queue come between those of the list, and similar ones after its end.
        return match next() {
            Some(t) if over && a.repeat != RepeatMode::Track => Some(at(&t.uri, a.context_index + 1, 0)),
            None if a.repeat == RepeatMode::Off && a.upcoming.len() < TOLD => Some(None),
            _ => None,
        };
    }
    let begun = a.context_index > 0 || a.shuffle || a.position_ms >= BEGUN;
    begun.then(|| at(&song.uri, a.context_index, a.position_ms / 1000 * 1000))
}
/// Which of the songs it is: of several the one closest to where it was.
fn found(place: &Place, tracks: &[Track]) -> Option<usize> {
    (0..tracks.len()).filter(|i| tracks[*i].uri == place.song).min_by_key(|i| i.abs_diff(place.n))
}

impl Desk {
    /// Follows what plays. It is only written to the disk once another list begins, and at the end.
    pub fn keep_place(&mut self) {
        let a = self.audio.clone();
        if a.context_uri != self.v.here.list {
            let left = lasts(&self.v.here.list) && self.v.here.since.is_some();
            (self.v.here.list, self.v.here.since) = (a.context_uri.clone(), None);
            if left {
                self.save()
            }
        }
        if self.extra.no_places || !a.is_playing() || a.audio_loading || !lasts(&a.context_uri) {
            return;
        }
        if self.v.here.since.get_or_insert_with(Instant::now).elapsed() < BRIEF {
            return;
        }
        let places = &mut self.extra.places;
        match place_of(&a) {
            // The same second again, as in most frames.
            Some(Some(p)) if places.first().is_some_and(|old| (&old.list, &old.song, old.ms) == (&p.list, &p.song, p.ms)) => (),
            Some(Some(p)) => put(places, p),
            Some(None) => places.retain(|p| p.list != a.context_uri),
            None => (),
        }
    }
    /// As if the list that plays had been on for long enough to be remembered.
    #[cfg(test)]
    pub fn long_here(&mut self) {
        self.v.here.since = Instant::now().checked_sub(BRIEF)
    }
    /// Takes back that a place was forgotten.
    pub fn place_back(&mut self) {
        if let Some(p) = self.v.here.forgotten.take() {
            put(&mut self.extra.places, p);
            self.save()
        }
    }
    /// Offers to go on where the list of this page was left. It makes room for itself and closes up again.
    pub fn place_line(&mut self, ui: &mut Ui, page: &Page) {
        if !matches!(page, Page::List(_) | Page::Album(_)) || self.v.rendering_old {
            return;
        }
        let Some((_, uri, tracks)) = page.playback() else { return };
        let on = self.audio.is_context_active(uri) || self.v.pending_play.as_ref().is_some_and(|r| r.uri() == uri);
        let place = self.extra.places.iter().find(|p| p.list == uri).filter(|_| !on && !self.extra.no_places);
        let there = place.is_some_and(|p| found(p, tracks).is_some());
        if there && self.v.here.offered.as_ref() != place {
            self.v.here.offered = place.cloned()
        }
        let base = if css::spotify() { motion::SWIFT } else { Tuning::SMOOTH };
        let id = Id::new(("place", uri));
        let k = ui.ctx.animate_bool(id, there, motion::tune(Move::Panel, base)).clamp(0., 1.);
        if k < 0.01 {
            return;
        }
        let line = row(ui, (ABOVE + HIGH) * k);
        let Some(p) = self.v.here.offered.clone().filter(|p| p.list == uri) else { return };
        let Some(t) = found(&p, tracks).map(|n| &tracks[n]).filter(|_| line.intersects(&ui.clip)) else { return };
        let (words, time) = (tf("Continue with {song}", &[("song", &t.title)]), format_ms(p.ms));
        let (size, small) = (14., 13.);
        let time_w = if p.ms < 1000 { 0. } else { ui.ctx.measure(&time, small, Weight::Regular).x.ceil() + 10. };
        // Cover, words, time and the button at the end.
        let (left, end) = (46., 40.);
        let words_w = ui.ctx.measure(&words, size, Weight::Semibold).x.ceil() + 1.;
        let w = (left + words_w + time_w + end).min(line.width());
        let a = sub(line, 0., line.height() - HIGH, w, HIGH);
        // It comes once it lies on nothing any more, and leaves before the page closes up.
        let (old, enabled) = (ui.opacity, ui.enabled);
        ui.opacity = old * ((k - 0.7) / 0.3).clamp(0., 1.);
        ui.enabled = enabled && there;
        let (r, h) = hit_line(ui, "place-go", a, &format!("{words}, {time}"));
        let (gel, color) = bezel(ui, &r, Tone::Main, 0.);
        let b = Rect::from_center_size(gel.rect.center(), a.size());
        let art = sub(b, 6., 6., 28., 28.);
        let round = if css::spotify() { 4. } else { 8. };
        self.cover(ui, art, &t.art, false, Icon::Music);
        let mut paint = ui.painter();
        paint.fill(art, round, Color::black(0.5 * h));
        paint.icon(art.center(), 14. * (0.7 + 0.3 * h), Icon::Play, Color::white(h));
        let free = w - left - time_w - end;
        text_snug(ui, sub(b, left, 0., free, HIGH), &words, size, Weight::Semibold, color);
        if time_w > 0. {
            text(ui, sub(b, left + words_w.min(free) + 8., 0., time_w, HIGH), &time, small, Weight::Regular, color.fade(0.62))
        }
        let away = icon(ui, "place-away", sub(b, w - 35., 5., 30., 30.), Icon::Close, tr("Forget this place"), false);
        (ui.opacity, ui.enabled) = (old, enabled);
        if away {
            self.forget_place(ui.ctx, uri)
        } else if r.clicked() {
            self.go_on_with(page, &p)
        }
    }
    fn forget_place(&mut self, ctx: &mut Context, uri: &str) {
        if let Some(n) = self.extra.places.iter().position(|p| p.list == uri) {
            self.v.here.forgotten = Some(self.extra.places.remove(n));
            self.save();
            ctx.close_toast(BACK);
            ctx.toast_action(Some(Icon::Check), tr("Place forgotten"), tr("Undo"), BACK)
        }
    }
    /// Plays the list from its place on, in the order it has now.
    fn go_on_with(&mut self, page: &Page, p: &Place) {
        let Some((label, uri, tracks)) = page.playback() else { return };
        let order = match page {
            Page::List(l) => Some(self.playlist_order(l)),
            Page::Album(a) => self.album_order(a),
            _ => None,
        };
        let Some(n) = found(p, tracks) else { return };
        let (songs, at) = match order {
            Some(o) => (o.iter().map(|i| tracks[*i].clone()).collect(), o.iter().position(|i| *i == n)),
            None => (tracks.to_vec(), Some(n)),
        };
        let ms = p.ms.min(tracks[n].duration_ms.saturating_sub(OVER));
        self.start_at(label, uri, &songs, at.unwrap_or(0), ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustify_player::UpcomingItem;

    fn song(uri: &str) -> Track {
        Track { uri: uri.into(), duration_ms: 200_000, ..Default::default() }
    }
    fn plays(uri: &str, n: usize, ms: u64, next: &[(&str, bool)]) -> PlayerState {
        let item = |(i, (uri, own)): (usize, &(&str, bool))| UpcomingItem { source: if *own { UpcomingSource::Context(i) } else { UpcomingSource::Autoplay(i) }, track: song(uri) };
        PlayerState {
            now_playing: Some(song(uri)),
            context_uri: "spotify:album:a".into(),
            context_song: uri.into(),
            context_index: n,
            position_ms: ms,
            duration_ms: 200_000,
            playing: true,
            upcoming: Arc::new(next.iter().enumerate().map(item).collect()),
            ..Default::default()
        }
    }
    fn short(p: Option<Option<Place>>) -> Option<Option<(String, usize, u64)>> {
        p.map(|p| p.map(|p| (p.song, p.n, p.ms)))
    }

    #[test]
    fn a_list_is_left_at_the_song_that_plays() {
        assert_eq!(short(place_of(&plays("b", 1, 80_400, &[("c", true)]))), Some(Some(("b".into(), 1, 80_000))));
        assert_eq!(short(place_of(&plays("a", 0, 30_000, &[("b", true)]))), None, "it has only just begun");
        assert_eq!(short(place_of(&plays("b", 1, 197_000, &[("c", true)]))), Some(Some(("c".into(), 2, 0))), "the song is over");
        // A song of the queue in between.
        let queued = PlayerState { context_song: "b".into(), ..plays("q", 1, 90_000, &[("c", true)]) };
        assert_eq!(place_of(&queued), None);
    }
    #[test]
    fn a_list_that_is_over_has_no_place() {
        assert_eq!(short(place_of(&plays("c", 2, 197_000, &[]))), Some(None));
        assert_eq!(short(place_of(&plays("c", 2, 90_000, &[]))), Some(Some(("c".into(), 2, 90_000))), "not yet");
        let similar = PlayerState { context_song: String::new(), ..plays("x", 2, 90_000, &[("y", false)]) };
        assert_eq!(place_of(&similar), Some(None));
        let again = PlayerState { repeat: RepeatMode::Context, ..plays("c", 2, 197_000, &[]) };
        assert_eq!(place_of(&again), None);
    }
    #[test]
    fn the_newest_places_stay_and_a_song_is_found_where_it_was() {
        let mut all = Vec::new();
        for n in 0..KEPT + 5 {
            put(&mut all, Place { list: n.to_string(), ..Default::default() })
        }
        put(&mut all, Place { list: "50".into(), ms: 7, ..Default::default() });
        assert_eq!((all.len(), all[0].ms, all[1].list.as_str()), (KEPT, 7, "104"));
        assert_eq!(all.iter().filter(|p| p.list == "50").count(), 1);
        let tracks = ["a", "b", "a", "c", "a"].map(song);
        let at = |n| found(&Place { song: "a".into(), n, ..Default::default() }, &tracks);
        assert_eq!((at(0), at(2), at(9)), (Some(0), Some(2), Some(4)));
        assert_eq!(found(&Place { song: "z".into(), ..Default::default() }, &tracks), None);
        assert!(lasts(LIKED) && lasts("spotify:album:a") && !lasts("spotify:artist:a") && !lasts(""));
    }
}
