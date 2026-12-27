//! The library: the column that is always there, its cover grid, track tables, local files and settings.
use super::*;
use menus::Menu;
use rust_glass::geometry::{lerp, smoothstep};
use rust_glass::widgets::scroll::{scroll_offset, scroll_to, set_scroll_offset};
use std::{cell::Cell, rc::Rc};

thread_local! {
    /// Whether the active settings search showed any row.
    static SETTINGS_FOUND: Cell<usize> = const { Cell::new(0) };
}

pub fn settings_hit_any(query: &str, labels: &[&str]) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    let mut haystack = String::new();
    for label in labels {
        for text in [*label, tr(label)] {
            haystack.push_str(text);
            haystack.push(' ');
            for key in crate::i18n::keys_for(text) {
                haystack.push_str(key);
                haystack.push(' ');
            }
        }
    }
    let haystack = haystack.to_lowercase();
    query.split_whitespace().all(|word| haystack.contains(word))
}

fn settings_hit(query: &str, label: &str) -> bool {
    settings_hit_any(query, &[label])
}

pub fn settings_mark() {
    SETTINGS_FOUND.set(SETTINGS_FOUND.get() + 1);
}

/// Library filters. At most four choices; none selected means everything.
pub const KINDS: [&str; 6] = ["Playlists", "Albums", "Artists", "Podcasts", "Audiobooks", "Folders"];
/// Height of an entry in the column: with its cover, as a line of text, and as a cover in the rail.
const ITEM: f32 = 46.;
const LINE: f32 = 30.;
const RAIL_ITEM: f32 = 54.;
/// Widths that covers in the column come close to, with a name below them and without.
const COVER: f32 = 124.;
const SMALL_COVER: f32 = 80.;
/// Height of a place in the column, and how high the column has to be for that.
const PLACE: f32 = 38.;
const TALL: f32 = 560.;
/// Between the places and the library, with the line in the middle.
const LIBRARY_GAP: f32 = 17.;

/// A filtered and sorted library, kept until something it is made of changes.
pub struct Found {
    page: Arc<Page>,
    /// How many pages there were for a search. The folders it looks into are among them.
    pages: usize,
    kind: Option<usize>,
    sort: LibrarySort,
    q: String,
    /// Without Liked Songs, which are among the places above the list.
    apart: bool,
    items: Rc<Vec<LibraryItem>>,
}
/// How an entry is drawn: a line of text, a cover next to two lines, or just a cover this large.
#[derive(Clone, Copy)]
enum Shape {
    Line,
    Row,
    Cover(f32),
}
/// A track table.
pub struct Rows<'a> {
    pub name: &'a str,
    pub uri: &'a str,
    pub tracks: &'a [Track],
    /// Row order into `tracks`, when the listener sorted the list.
    pub order: Option<&'a [usize]>,
    /// Set for the listener's own playlist: its rows can be moved and removed from the menu.
    pub own: Option<&'a PlaylistPage>,
    pub limit: usize,
    /// Album pages leave covers out, they would all be the same.
    pub art: bool,
}
/// How far outside of the window songs have to be let go to leave their list. The library is at the edge of
/// it, and one that is only just missed there is not meant to take them away.
const OUTSIDE: f32 = 16.;
/// How long songs are held over a button until it opens what it is for, in seconds.
const OPENS: f64 = 0.45;
/// Size of the plate with what is dragged, and how far its cover and its text are from its left end.
pub const PLATE: Vec2 = vec2(236., 56.);
pub const PLATE_ART: f32 = 9.;
pub const PLATE_TEXT: f32 = 56.;
/// The middle of its cover, where it is held when it comes from a card, and its corner, where it is held while
/// it is small. That leaves the most of what is under it to be seen.
const PLATE_GRIP: Vec2 = vec2(28., 30.);
const PLATE_CORNER: Vec2 = vec2(9., 9.);
/// Where the plate is while the pointer at `p` has it at the point `hold`. It stays in the hand up to the edge
/// of the window `s`. Past that, `out` of 1, all of it is shown at the edge.
fn plate_at(p: Vec2, hold: Vec2, size: Vec2, s: Rect, out: f32) -> Rect {
    let a = Rect::from_min_size(p - hold, size);
    a.lerp(&a.clamp_inside(s.shrink(8.)), out)
}
/// Songs that are dragged from a track table, to a playlist or out of the one they are in.
#[derive(Clone)]
pub struct Carried {
    tracks: Arc<[Track]>,
    /// The list they are dragged from.
    list: String,
    /// The ids of their rows there, if it is the listener's own playlist.
    pub rows: Vec<String>,
    /// Where on the plate the pointer holds them, as if the plate had been lifted off their row.
    hold: Vec2,
    /// How far the left end of the plate was from that of the row.
    lead: f32,
    from: Arc<Origin>,
}
/// What a click on the row of a song plays: a list with this name, in the order it is shown in, from `at` on.
struct Origin {
    name: String,
    uri: String,
    tracks: Vec<Track>,
    at: usize,
}
impl Carried {
    #[cfg(test)]
    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }
    /// Whether they are rows of the listener's own playlist `uri`.
    pub fn rows_of(&self, uri: &str) -> bool {
        !self.rows.is_empty() && self.list == canonical_uri(uri)
    }
    fn liked(&self) -> bool {
        matches!(self.list.as_str(), LIKED | LIKED_SONGS_URI)
    }
    fn addable(&self) -> bool {
        self.tracks.iter().all(|t| t.uri.starts_with("spotify:") && !local_files::is_local_uri(&t.uri))
    }
    /// What letting go of them over `i` does, if it takes them.
    fn joins(&self, i: &LibraryItem) -> Option<&'static str> {
        match i.kind {
            LibraryKind::Playlist if i.subtitle == "You" && canonical_uri(&i.uri) != self.list && self.addable() => Some(tr("Add to playlist")),
            // Songs are liked one at a time.
            LibraryKind::LikedSongs if self.tracks.len() == 1 && !self.liked() && self.addable() => Some(tr("Add to Liked Songs")),
            _ => None,
        }
    }
    /// What letting go of them outside of the window does, if they can leave their list.
    fn leaves(&self) -> Option<&'static str> {
        if self.liked() {
            (self.tracks.len() == 1).then(|| tr("Remove from Liked Songs"))
        } else {
            (!self.rows.is_empty()).then(|| tr("Remove from playlist"))
        }
    }
}
/// What letting go of something that is dragged does where it is held.
#[derive(Clone, Copy, PartialEq)]
pub enum Held {
    Rests,
    Joins,
    Leaves,
}
impl Held {
    /// Its color in the version that is shown, on a `bright` window or a dark one.
    fn color(self, bright: bool) -> Option<Color> {
        // The accent is that of the theme.
        let accent = accent_color();
        let red = match (self, css::skin()) {
            (Held::Rests, _) => return None,
            (Held::Joins, _) => return Some(accent),
            (Held::Leaves, Skin::Glass) => PINK,
            (Held::Leaves, Skin::Spotify) => spotify::RED,
            (Held::Leaves, Skin::Apple) => apple::RED[bright as usize],
        };
        // Some themes have an accent that is nearly the same. Leaving never looks like joining there.
        let apart = |c: &Color| vec2(vec2(c.r - accent.r, c.g - accent.g).length(), c.b - accent.b).length() >= 0.3;
        Some([red, DANGER].into_iter().find(apart).unwrap_or(Color::hex(0xff9f0a)))
    }
}
/// `c` as it colors glass that has text on it. Of a bright color there is less.
fn glass_tint(c: Color) -> Color {
    c.fade(0.34 - 0.5 * (c.luma() - 0.7).max(0.))
}
/// The mark under an entry of the library that takes what is held over it, `t` of it: a drop of glass in the
/// color of the theme, the outline of Spotify, or the filled line of Music.
fn drop_mark(ui: &mut Ui, id: Id, a: Rect, round: f32, t: f32) {
    if t < 0.005 {
        return;
    }
    let accent = accent_color();
    match css::skin() {
        Skin::Glass => {
            let m = Material { tint: Some(glass_tint(accent)), shadow: 0.12, ..ui.ctx.theme.regular };
            let mut g = Glass::new(a, Corner::Radius(round), m).presence(t);
            ui.ctx.prepare_glass(id, &mut g, false);
            ui.painter().glass(&g);
            // In a folded library little more than the edge is seen around the cover.
            ui.painter().stroke(a.shrink(0.5), round, 1.5, accent.fade(0.6 * t))
        }
        Skin::Spotify => {
            ui.painter().fill(a, round, Color::white(0.1 * t));
            ui.painter().stroke(a.shrink(1.), round, 2., accent.fade(t))
        }
        Skin::Apple => {
            let color = apple::drop_color(ui.ctx.negative());
            ui.painter().fill(a, round, color.fade(t))
        }
    }
}
/// The line between two rows where what is dragged goes, `t` of it: a drop of glass that is drawn long in the
/// version of that, the thin line of Spotify, and in Music the one of macOS, which begins with a ring.
pub fn slot_line(ui: &mut Ui, id: Id, a: Rect, t: f32) {
    slot_line_ex(ui, id, a, t, 0.)
}
/// [`slot_line`], drawn stronger by `swell` where what is dragged goes well.
fn slot_line_ex(ui: &mut Ui, id: Id, a: Rect, t: f32, swell: f32) {
    if t < 0.005 {
        return;
    }
    let accent = accent_color();
    let line = |tall: f32| Rect::from_center_size(a.center(), vec2(a.width() * lerp(0.86, 1., t), tall));
    match css::skin() {
        Skin::Glass => {
            ui.painter().fill(line(12. + 8. * swell), Corner::Capsule, accent.fade((0.14 + 0.1 * swell) * t));
            let m = Material { tint: Some(accent.fade(0.8)), shadow: 0.1, ..ui.ctx.theme.regular };
            let drop = line(5. + 3. * swell);
            let mut g = Glass::new(drop, Corner::Capsule, m).presence(t);
            ui.ctx.prepare_glass(id, &mut g, false);
            ui.painter().glass(&g);
            ui.painter().stroke(drop, Corner::Capsule, 1., accent.lerp(Color::WHITE, 0.35).fade(0.9 * t))
        }
        Skin::Spotify => ui.painter().fill(line(2. + 2. * swell), 1. + swell, accent.fade(t)),
        Skin::Apple => {
            ui.painter().fill(line(3. + 11. * swell), Corner::Capsule, accent.fade(0.16 * swell.min(1.) * t));
            let ring = Rect::from_center_size(vec2(a.left() + 4., a.center().y), Vec2::splat(8.));
            ui.painter().fill(Rect { min: vec2(ring.right(), a.center().y - 1.), max: vec2(a.right(), a.center().y + 1.) }, 1., accent.fade(t));
            ui.painter().stroke(ring.shrink(1.), Corner::Capsule, 2., accent.fade(t))
        }
    }
}
/// Where the rows `moving` go when they are let go in front of row `slot` of a list with these ids. Nothing
/// when they are there already.
fn place_between(uids: &[String], moving: &HashSet<&str>, slot: usize) -> Option<changes::Position> {
    use changes::Position::*;
    let moves = |i: &usize| moving.contains(uids[*i].as_str());
    let mut at = (0..uids.len()).filter(moves);
    let first = at.next()?;
    let (last, more) = at.fold((first, 1), |(_, n), i| (i, n + 1));
    if last + 1 - first == more && (first..=last + 1).contains(&slot) {
        return None;
    }
    let rests = |i: &usize| !moves(i);
    let slot = slot.min(uids.len());
    let Some(above) = (0..slot).rev().find(rests) else { return Some(Top) };
    // A row that was only just added has no id yet.
    if !uids[above].is_empty() {
        return Some(AfterUid(uids[above].clone()));
    }
    (slot..uids.len()).find(rests).filter(|i| !uids[*i].is_empty()).map(|i| BeforeUid(uids[i].clone()))
}
/// How far the row `i` gives way to what is held in front of row `slot`.
fn gives_way(i: usize, slot: Option<usize>) -> f32 {
    slot.map_or(0., |s| if i < s { -3. } else { 3. })
}
pub fn item_route(i: &LibraryItem) -> Option<Route> {
    match i.kind {
        LibraryKind::YourEpisodes => Some(Route::item(&format!("spotify:playlist:{YOUR_EPISODES_PLAYLIST_ID}"))),
        LibraryKind::Folder => Some(Route::Library(i.uri.clone())),
        _ => Route::link(&i.uri),
    }
}
/// "Album, Vera Lund": the kind first, then whatever is known.
pub fn item_line(i: &LibraryItem) -> String {
    use LibraryKind::*;
    let raw_kind = match i.kind {
        Playlist => "Playlist",
        Album if rustify_core::prerelease::is_uri(&i.uri) => "Coming soon",
        Album => "Album",
        Artist => "Artist",
        Show | YourEpisodes | Episode => "Podcast",
        Audiobook => "Audiobook",
        Folder => "Folder",
        LikedSongs | Other => "",
    };
    let kind = tr(raw_kind);
    let count = i.count.filter(|_| i.kind == LikedSongs && i.subtitle.is_empty()).map(|n| i18n::tn("{count} song", "{count} songs", n as u64));
    let more = count.as_deref().unwrap_or(&i.subtitle);
    // Spotify repeats the kind for artists, in English whichever language Rustify speaks.
    let more = if more == kind || more == raw_kind || !readable(more) { "" } else { i18n::label(more) };
    [kind, more].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(if css::spotify() { " • " } else { ", " })
}
/// Owners who never chose a name come as a generated id, which tells a reader nothing.
pub fn readable(name: &str) -> bool {
    let generated = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    !(name.len() >= 20 && name.bytes().all(generated) && name.bytes().any(|b| b.is_ascii_digit()))
}
fn item_icon(i: &LibraryItem) -> Icon {
    match i.kind {
        LibraryKind::LikedSongs => Icon::Heart,
        LibraryKind::Folder => Icon::Folder,
        LibraryKind::Artist => Icon::User,
        LibraryKind::Show | LibraryKind::YourEpisodes | LibraryKind::Episode => Icon::Mic,
        _ => Icon::Music,
    }
}
pub fn item_card(i: &LibraryItem) -> Card {
    let round = i.kind == LibraryKind::Artist;
    let uri = item_route(i).map_or_else(|| i.uri.clone(), |r| r.uri().to_owned());
    let title = item_title(&i.uri, &i.name).to_owned();
    Card { uri, kind: if round { EntityKind::Artist } else { EntityKind::Other }, title, subtitle: item_line(i), art: i.art.clone(), color: i.color, round, track: None }
}
/// Whether an entry belongs under `kind`, an index into [`KINDS`]. Folders hold playlists, so
/// they are under both.
fn fits(i: &LibraryItem, kind: usize) -> bool {
    use LibraryKind::*;
    match kind {
        0 => matches!(i.kind, Playlist | LikedSongs | Folder),
        1 => i.kind == Album,
        2 => i.kind == Artist,
        3 => matches!(i.kind, Show | YourEpisodes | Episode),
        4 => i.kind == Audiobook,
        _ => i.kind == Folder,
    }
}
/// The later of the days an entry was played and saved.
fn used(i: &LibraryItem) -> &str {
    if i.played_at > i.added_at { &i.played_at } else { &i.added_at }
}
/// Sorts by creator: what is yours, then everybody else by name, then what has no creator.
fn creator(i: &LibraryItem) -> (u8, String, String) {
    let by = match i.kind {
        LibraryKind::LikedSongs | LibraryKind::YourEpisodes => "You",
        LibraryKind::Artist => &i.name,
        LibraryKind::Folder => "",
        _ => Some(&*i.subtitle).filter(|s| readable(s)).unwrap_or_default(),
    };
    (if by == "You" { 0 } else if by.is_empty() { 2 } else { 1 }, by.to_lowercase(), i.name.to_lowercase())
}
/// Entries of one kind that match `q`, sorted, pinned ones first.
pub fn filter<'a>(all: impl Iterator<Item = &'a LibraryItem>, kind: Option<usize>, q: &str, sort: LibrarySort) -> Vec<LibraryItem> {
    let q = q.trim().to_lowercase();
    let mut seen = HashSet::new();
    let mut out: Vec<_> = all
        .filter(|i| {
            // Every artist has the subtitle "Artist", so it says nothing about a match.
            kind.is_none_or(|k| fits(i, k)) && (q.is_empty() || i.name.to_lowercase().contains(&q) || i.kind != LibraryKind::Artist && i.subtitle.to_lowercase().contains(&q))
        })
        .filter(|i| q.is_empty() || seen.insert(&i.uri))
        .cloned()
        .collect();
    // All of these are stable: what has no date keeps the order Spotify sent.
    match sort {
        LibrarySort::Recents => out.sort_by(|a, b| used(b).cmp(used(a))),
        LibrarySort::Added => out.sort_by(|a, b| b.added_at.cmp(&a.added_at)),
        LibrarySort::Name => out.sort_by_cached_key(|i| i.name.to_lowercase()),
        LibrarySort::Creator => out.sort_by_cached_key(creator),
        LibrarySort::Year => out.sort_by_key(|i| std::cmp::Reverse(i.year)),
    }
    // Liked Songs and Your Episodes were never saved on a day, and would end up last for it.
    let undated = |i: &LibraryItem| {
        matches!(i.kind, LibraryKind::LikedSongs | LibraryKind::YourEpisodes)
            && match sort {
                LibrarySort::Recents => used(i).is_empty(),
                LibrarySort::Added => i.added_at.is_empty(),
                _ => false,
            }
    };
    out.sort_by_key(|i| (!i.pinned, !undated(i)));
    out
}

/// The covers of a page of the Apple Music version in the order chosen there, pinned ones first. What
/// lacks what it is sorted by comes last in both directions.
pub fn ordered(mut items: Vec<LibraryItem>, order: CardOrder) -> Vec<LibraryItem> {
    fn by<K: Ord>(items: &mut [LibraryItem], desc: bool, key: impl Fn(&LibraryItem) -> Option<K>) {
        items.sort_by_cached_key(|i| {
            let k = key(i);
            (k.is_none(), if desc { (None, k.map(std::cmp::Reverse)) } else { (k, None) })
        })
    }
    let day = |s: &str| Some(s.to_owned()).filter(|s| !s.is_empty());
    // All of these are stable, so what is sorted by first decides last.
    by(&mut items, false, |i| Some(i.name.to_lowercase()));
    if order.by_year {
        by(&mut items, false, |i| i.year)
    } else if order.key != LibrarySort::Creator {
        by(&mut items, false, |i| Some(creator(i)))
    }
    match order.key {
        LibrarySort::Recents => by(&mut items, order.desc, |i| day(used(i))),
        LibrarySort::Added => by(&mut items, order.desc, |i| day(&i.added_at)),
        LibrarySort::Name => by(&mut items, order.desc, |i| Some(i.name.to_lowercase())),
        LibrarySort::Creator => by(&mut items, order.desc, |i| {
            let (group, name, _) = creator(i);
            Some((group, name))
        }),
        LibrarySort::Year => by(&mut items, order.desc, |i| i.year),
    }
    // Liked Songs were never saved on a day.
    let undated = |i: &LibraryItem| i.kind == LibraryKind::LikedSongs && matches!(order.key, LibrarySort::Recents | LibrarySort::Added) && used(i).is_empty();
    items.sort_by_key(|i| (!i.pinned, !undated(i)));
    items
}

impl Desk {
    /// The order of the page of albums or of playlists. Until one is chosen there, that of the library.
    pub fn card_order(&self, place: apple::Place) -> CardOrder {
        let chosen = if place == apple::Place::Albums { self.extra.album_order } else { self.extra.playlist_order };
        chosen.unwrap_or_else(|| CardOrder::new(self.extra.library_sort))
    }
    /// The order of the discography of an artist, the newest first until another one is chosen.
    pub fn record_order(&self) -> CardOrder {
        self.extra.record_order.unwrap_or_else(|| CardOrder::new(LibrarySort::Year))
    }
    /// What the column and the library page show, or the `whole` library for the rail.
    pub fn found(&mut self, whole: bool) -> Option<Rc<Vec<LibraryItem>>> {
        // Folded, the field of the library is gone, and so is what it filtered.
        let q = if whole { "" } else { self.library_filter() }.to_owned();
        self.sorted(whole as usize, &Route::library(), self.v.kind.filter(|_| !whole), q)
    }
    /// The entries of these `kinds` that match `q` for one `place` of the Apple Music version, sorted like
    /// that and then by the `order` of a page. They are kept until the library changes.
    pub fn shelf_for(&self, ctx: &mut Context, place: &'static str, kinds: &[LibraryKind], q: &str, sort: LibrarySort, order: Option<CardOrder>) -> Rc<Vec<LibraryItem>> {
        let page = self.pages.get(&Route::library()).cloned().map(Same);
        remember(ctx, Id::new(("library-shelf", place)), (page, q.to_owned(), sort, order), || {
            let items = filter(self.library().iter().filter(|i| kinds.contains(&i.kind)), None, q, sort);
            order.map_or_else(|| items.clone(), |o| ordered(items.clone(), o))
        })
    }
    /// What the library is searched for. The search above the page leaves it alone.
    fn library_filter(&self) -> &str {
        if self.v.library_search && !self.v.rail { &self.v.library_query } else { "" }
    }
    fn sorted(&mut self, slot: usize, route: &Route, kind: Option<usize>, q: String) -> Option<Rc<Vec<LibraryItem>>> {
        let page = self.pages.get(route)?.clone();
        let sort = self.extra.library_sort;
        let search = !q.trim().is_empty();
        let pages = if search { self.pages.len() } else { 0 };
        let apart = slot < 2 && self.v.liked_apart && !search;
        if let Some(f) = self.v.found[slot].as_ref().filter(|f| Arc::ptr_eq(&f.page, &page) && (f.pages, f.kind, f.sort, f.apart) == (pages, kind, sort, apart) && f.q == q) {
            return Some(f.items.clone());
        }
        // A search looks into folders too. Those that are not loaded yet join in when they arrive.
        let (mut lists, mut n, mut seen) = (vec![page.clone()], 0, HashSet::new());
        while search && n < lists.len() {
            if let Page::Library(l) = &*lists[n].clone() {
                for i in l.items.iter().filter(|i| i.kind == LibraryKind::Folder && seen.insert(i.uri.clone())) {
                    let folder = Route::Library(i.uri.clone());
                    if self.errors.contains_key(&folder) && !self.loading.contains_key(&folder) {
                        self.errors.remove(&folder);
                        self.reload(folder.clone());
                    } else {
                        self.ensure(&folder);
                    }
                    lists.extend(self.pages.get(&folder).cloned())
                }
            }
            n += 1
        }
        let all = lists.iter().flat_map(|p| match &**p {
            Page::Library(l) => &l.items[..],
            _ => &[],
        });
        let mut items = if slot == 2 {
            let plays = self.v.library_plays.entry(route.clone()).or_default();
            let held: Vec<_> = all
                .map(|i| {
                    let played_at = plays.entry(i.uri.clone()).or_insert_with(|| i.played_at.clone()).clone();
                    LibraryItem { played_at, ..i.clone() }
                })
                .collect();
            filter(held.iter(), kind, &q, sort)
        } else {
            filter(all, kind, &q, sort)
        };
        if apart {
            items.retain(|i| i.kind != LibraryKind::LikedSongs)
        }
        let items = Rc::new(items);
        self.v.found[slot] = Some(Found { page, pages, kind, sort, q, apart, items: items.clone() });
        Some(items)
    }
    /// Where [`sidebar_index`] says they are. Home is above the page, next to the search.
    fn places(&self) -> [(Icon, &'static str, Route); 8] {
        [
            (Icon::Home, "Home", Route::home()),
            (Icon::Search, "Search", Route::Search(String::new())),
            (Icon::Heart, "Liked Songs", Route::item(LIKED)),
            (Icon::Clock, "Recents", Route::Recents(0)),
            (Icon::Chart, "Listening stats", Route::Stats),
            (Icon::Folder, "Local files", Route::Files),
            (Icon::Palette, "Themes", Route::Themes),
            (Icon::Books, "Library", Route::library()),
        ]
    }
    /// The page with the listener's own files, not the downloads it shares a place with.
    pub fn go_local(&mut self) {
        self.go(Route::Files);
        self.v.files_tab = 0
    }
    pub fn visit(&mut self, route: Route) {
        if route == Route::Files {
            self.v.files_tab = 0;
        }
        // Settings are below everything else.
        let index = sidebar_index(&route).unwrap_or(usize::MAX);
        self.navigate_side(route, index)
    }
    pub fn fold_library(&mut self, fold: bool) {
        if fold {
            self.v.searching = false;
        }
        if self.v.library_narrow {
            self.v.library_open = !fold;
        } else if self.extra.compact != fold {
            self.extra.compact = fold;
            self.save()
        }
    }
    /// Highlights the library panel while a saveable card is dragged and saves it on drop.
    pub fn library_drop_target(&mut self, ctx: &mut Context, shelf: Rect, corner: f32) {
        let dragged = ctx.dragged::<LibraryItem>();
        let over = ctx.drag_over::<LibraryItem>(shelf);
        self.v.library_drop_over = over;
        self.v.drag_in_library = ctx.dragged_id().is_some() && ctx.input.pointer.is_some_and(|p| shelf.contains(p));
        let hint = ctx.animate_bool(Id::new("library-drop-hint"), dragged.is_some(), Tuning::SNAP).clamp(0., 1.);
        let hot = ctx.animate_bool(Id::new("library-drop-over"), over, Tuning::SNAP).clamp(0., 1.);
        if hint > 0.005 || hot > 0.005 {
            let layer = ctx.layer(Id::new("library-drop"), Order::Bar);
            let mut p = ctx.painter(layer, shelf.expand(4.));
            let accent = accent_color();
            if hot > 0.005 {
                p.fill(shelf, corner, accent.fade(0.12 * hot));
            }
            p.stroke(shelf, corner, lerp(1.5, 2.0, hot), accent.fade(0.28 * hint + 0.52 * hot));
        }
        if let Some(item) = ctx.take_drop::<LibraryItem>(shelf) {
            self.v.library_drop_over = false;
            // To where the covers of its entries are, at the height it is let go at.
            let y = ctx.input.pointer.map_or(shelf.center().y, |p| p.y);
            let x = shelf.left() + (shelf.width() * 0.5).min(38.);
            self.lands_in(Rect::from_center_size(vec2(x, y), Vec2::splat(36.)), &item.uri);
            if self.saved(&item.uri) {
                ctx.toast(
                    Some(Icon::Check),
                    if item.kind == LibraryKind::Artist {
                        tr("Following|done")
                    } else {
                        tr("Saved to Your Library")
                    },
                );
            } else {
                self.change(ctx, changes::Change::Save(item, true));
            }
        }
    }
    /// Picks up the song `src` of `list` once its row is pulled away, and with it the others that are
    /// selected. The plate they are carried on lies on the row `from` its left end. Returns whether it is on
    /// its way.
    pub fn carry_song(&mut self, ui: &mut Ui, r: &Response, list: &Rows, src: usize, from: f32) -> bool {
        let i = &ui.ctx.input;
        let pulled = i.pointer.filter(|p| (*p - i.press_origin).length() > 6.);
        // The names of artists and albums on the row are links, but the song can be taken there too.
        if let Some(p) = pulled.filter(|_| ui.ctx.dragged_id().is_none() && ui.ctx.holds_in(r.rect, ui.layer)) {
            let selected = |n: &usize| list.tracks.get(*n).is_some_and(|t| self.v.selected_tracks.contains(&t.uri));
            let several = self.v.selecting && canonical_uri(list.uri) == self.v.selection_uri && selected(&src);
            let picked: Vec<usize> = match list.order {
                _ if !several => vec![src],
                Some(order) => order.iter().copied().filter(selected).collect(),
                None => (0..list.tracks.len()).filter(selected).collect(),
            };
            let row = |n: &usize| list.own?.uids.get(*n).filter(|x| !x.is_empty()).cloned();
            let shown = |o: &[usize]| o.iter().filter_map(|n| list.tracks.get(*n).cloned()).collect();
            let origin = Origin {
                name: list.name.into(),
                uri: list.uri.into(),
                tracks: list.order.map_or_else(|| list.tracks.to_vec(), shown),
                at: list.order.and_then(|o| o.iter().position(|n| *n == src)).unwrap_or(src),
            };
            let songs = Carried {
                from: Arc::new(origin),
                tracks: picked.iter().filter_map(|n| list.tracks.get(*n).cloned()).collect(),
                list: canonical_uri(list.uri),
                // One that was only just added has no id yet.
                rows: picked.iter().map(row).collect::<Option<_>>().unwrap_or_default(),
                hold: ui.ctx.input.press_origin - landing::on_row(r.rect.left() + from, r.rect.center().y).min,
                lead: from,
            };
            if !songs.tracks.is_empty() {
                // The row does not go pale all at once.
                self.row_taken(ui.ctx, r.id);
                ui.ctx.start_drag(r.id, Box::new(songs), p - r.rect.min, r.rect.size())
            }
        }
        let carried = ui.ctx.dragged_id() == Some(r.id);
        if carried {
            self.drag_home(ui.ctx, landing::on_row(r.rect.left() + from, r.rect.center().y))
        }
        carried
    }
    /// Marks the entry `i` of the library at `a` while it can take the songs that are held over it, and
    /// adds them once they are let go there. It is called before the entry is drawn, which lies on the mark.
    /// They go into its cover at `art`. Returns whether it takes them.
    pub fn song_target(&mut self, ui: &mut Ui, a: Rect, round: f32, i: &LibraryItem, art: Rect) -> bool {
        let seen = a.intersect(ui.clip);
        let songs = if ui.ctx.drag_over::<Carried>(seen) { ui.ctx.dragged::<Carried>() } else { None };
        let id = ui.make_id(("song-target", &i.uri));
        // A folder takes none itself. It opens for them.
        if i.kind == LibraryKind::Folder {
            let waits = songs.is_some_and(|s| s.addable());
            let t = ui.ctx.animate_bool(id, waits, Tuning::SNAP).clamp(0., 1.);
            drop_mark(ui, id, a, round, t * 0.6);
            if waits {
                self.hold_over_folder(ui.ctx, &i.uri)
            }
            return false;
        }
        let takes = songs.and_then(|songs| Some((songs.joins(i)?, songs)));
        let t = ui.ctx.animate_bool(id, takes.is_some(), Tuning::SNAP).clamp(0., 1.);
        drop_mark(ui, id, a, round, t);
        let Some((what, songs)) = takes else { return false };
        self.v.song_drop = Some((what, Icon::Plus));
        if ui.ctx.take_drop::<Carried>(seen).is_none() {
            return true;
        }
        // Songs that it has already go back to where they were, until the listener has decided.
        let list = i.kind == LibraryKind::Playlist;
        if self.pending.is_none() && !(list && self.has_songs(&i.uri, &songs.tracks)) {
            self.lands_in(art, &i.uri)
        }
        if list {
            self.drop_selection(&songs);
            self.add_songs(ui.ctx, &i.uri, &i.name, songs.tracks)
        } else if self.saved(&songs.tracks[0].uri) {
            ui.ctx.toast(Some(Icon::Info), tr("Already in Liked Songs"))
        } else {
            self.like(ui.ctx, &songs.tracks[0])
        }
        true
    }
    /// The plus at `a` makes a new playlist of the songs that are let go over it. To be called before its sign is
    /// drawn, which lies on the mark.
    pub fn plus_target(&mut self, ui: &mut Ui, a: Rect, round: f32) {
        let seen = a.expand(4.).intersect(ui.clip);
        let songs = if ui.ctx.drag_over::<Carried>(seen) { ui.ctx.dragged::<Carried>().filter(Carried::addable) } else { None };
        let id = ui.make_id("plus-target");
        let t = ui.ctx.animate_bool(id, songs.is_some(), Tuning::SNAP).clamp(0., 1.);
        drop_mark(ui, id.with("mark"), a, round, t);
        let Some(songs) = songs else { return };
        self.v.song_drop = Some((tr("Create playlist"), Icon::Plus));
        self.v.drag_over_small = true;
        if ui.ctx.take_drop::<Carried>(seen).is_some() {
            self.lands_in(a, "plus");
            self.drop_selection(&songs);
            self.new_list_of(ui.ctx, songs.tracks, String::new())
        }
    }
    /// Songs that were dragged together are not selected any more, unless they have to wait for another edit.
    fn drop_selection(&mut self, songs: &Carried) {
        if self.pending.is_none() && songs.tracks.iter().all(|t| self.v.selected_tracks.contains(&t.uri)) {
            self.clear_track_selection()
        }
    }
    /// Whether the songs that are held over the playlist `list` can be put between its rows: it is the one they
    /// are from, and it is shown in its own order.
    fn sorts_here(&self, songs: &Carried, list: &Rows) -> bool {
        let whole = |o: &[usize]| o.len() == list.tracks.len() && o.iter().enumerate().all(|(i, n)| i == *n);
        songs.rows_of(list.uri)
            && list.own.is_some_and(|l| l.uids.len() == list.tracks.len())
            && self.playlist_sort_for(list.uri, false).key == PlaylistSort::Custom
            && list.order.is_none_or(whole)
    }
    /// In front of which row of `list` the songs go that are held over its rows in `area`, `n` of them and each
    /// `step` tall. Lets go of there, they are moved.
    pub fn row_slot(&mut self, ui: &mut Ui, list: &Rows, area: Rect, step: f32, n: usize) -> Option<usize> {
        let seen = area.expand2(vec2(0., step * 0.5)).intersect(ui.clip);
        if !ui.ctx.drag_over::<Carried>(seen) || !self.over(ui, seen) {
            return None;
        }
        let (p, songs) = (ui.ctx.input.pointer?, ui.ctx.dragged::<Carried>()?);
        if !self.sorts_here(&songs, list) {
            return None;
        }
        let slot = (((p.y - area.top()) / step).round().max(0.) as usize).min(n);
        let gap = area.top() + step * slot as f32 - if self.mixes(list.uri) { mixer::GAP * 0.5 } else { 0. };
        let moving = songs.rows.iter().map(String::as_str).collect();
        let place = place_between(&list.own?.uids, &moving, slot)?;
        if ui.ctx.take_drop::<Carried>(seen).is_some() {
            if self.pending.is_none() {
                let above = list.own?.uids[..slot].iter().filter(|u| songs.rows.contains(u)).count();
                self.lands_on(landing::on_row(area.left() + songs.lead, area.top() + step * ((slot - above) as f32 + 0.5)))
            }
            self.drop_selection(&songs);
            self.v.glide.by_hand = true;
            self.change(ui.ctx, changes::Change::Move(list.uri.into(), songs.rows, place));
            return None;
        }
        self.over_gap(ui.ctx, list, &songs, slot, gap);
        Some(slot)
    }
    /// The line in front of row `slot`, which comes and goes with a motion. `y` is where it is.
    pub fn row_line(&mut self, ui: &mut Ui, area: Rect, slot: Option<usize>, y: impl Fn(usize) -> f32) {
        let id = ui.make_id("row-line");
        let mut at: usize = ui.ctx.get(id);
        let t = ui.ctx.animate_bool(id.with("shown"), slot.is_some(), Tuning::SNAP).clamp(0., 1.);
        if let Some(slot) = slot {
            at = slot;
            ui.ctx.set(id, at)
        }
        let y = y(at);
        let swell = self.gap_swell(ui.ctx, id.with("swell"));
        slot_line_ex(ui, id.with("line"), rect(area.left() + 4., y - 8., area.width() - 8., 16.), t, swell)
    }
    /// How far a row is out of the way of what is held in front of row `slot`. Those of Spotify stay, and so do those
    /// that have `room` between them already, unless the gap tells how the songs go there.
    pub fn row_aside(&mut self, ui: &mut Ui, id: Id, i: usize, slot: Option<usize>, room: bool) -> f32 {
        if slot.is_some() {
            self.v.rows_part = ui.ctx.time
        }
        if ui.ctx.time - self.v.rows_part > 1. || self.v.rows_part == 0. {
            return 0.;
        }
        let (to, tuning) = match self.magnet(ui.ctx).filter(|_| slot.is_some()) {
            Some(m) => (m.way(i), magnet::Magnet::opens()),
            None => (if room || css::spotify() { 0. } else { gives_way(i, slot) }, Tuning::SNAP),
        };
        ui.ctx.animate(id.with("aside"), to, tuning)
    }
    /// Plays what is carried, as a click on its row does. Several songs are played one after the other.
    pub fn play_carried(&mut self, ctx: &mut Context, songs: &Carried) {
        let (t, from) = (&songs.tracks[0], &songs.from);
        if songs.tracks.iter().all(|t| self.track_blocked(t)) {
            return ctx.toast(Some(Icon::Warning), tr("This artist is blocked."));
        }
        if let Route::Search(q) = &self.route {
            let q = q.clone();
            self.extra.remember(&q);
            self.remember_history(recent_item_from_track(t))
        }
        if songs.tracks.len() > 1 {
            self.start(&from.name, &from.uri, &songs.tracks, 0);
            self.clear_track_selection()
        } else if from.uri.is_empty() {
            self.single(t)
        } else {
            self.start(&from.name, &from.uri, &from.tracks, from.at)
        }
    }
    /// Puts what is carried in front of the song `at` of those that come, or at the end of the queue.
    pub fn queue_carried(&mut self, ctx: &mut Context, songs: &Carried, at: Option<usize>) {
        let list = songs.list.as_str();
        if let Some(t) = songs.tracks.first().filter(|_| songs.tracks.iter().all(|t| own_files::is_away(list, t))) {
            return self.tell_away(t);
        }
        let tracks: Vec<Track> = songs.tracks.iter().filter(|t| !self.track_blocked(t) && !own_files::is_away(list, t)).cloned().collect();
        if tracks.is_empty() {
            return ctx.toast(Some(Icon::Warning), tr("This artist is blocked."));
        }
        match at.filter(|_| self.remote_target().is_none() && !self.v.jam.is_guest()) {
            Some(at) => self.player.insert_upcoming(at, tracks),
            None => tracks.iter().for_each(|t| self.queue_track_active(t, false)),
        }
        if songs.tracks.len() > 1 {
            self.clear_track_selection()
        }
        ctx.toast(Some(Icon::Queue), tr("Added to queue"))
    }
    /// The player at `a` plays the songs that are let go over it. Its button for the queue opens the panel after
    /// a moment, where they can be put in their place, and takes them as well. `round` is the corner of the
    /// player. To be called before its content, which lies on the mark.
    pub fn player_target(&mut self, ui: &mut Ui, a: Rect, round: f32) {
        let button = std::mem::take(&mut self.v.queue_button);
        // Without a song there is no cover yet. It comes at that end of the player.
        let art = Some(std::mem::take(&mut self.v.player_art)).filter(|r| r.is_positive()).unwrap_or_else(|| sub(a, 14., a.height() * 0.5 - 20., 40., 40.));
        self.v.player_bar = a;
        let held = ui.ctx.drag_over::<Carried>(a);
        let queue = held && ui.ctx.input.pointer.is_some_and(|p| button.contains(p));
        let id = ui.make_id("player-target");
        let t = ui.ctx.animate_bool(id, held && !queue, Tuning::SNAP).clamp(0., 1.);
        drop_mark(ui, id.with("mark"), a, round, t);
        let t = ui.ctx.animate_bool(id.with("queue"), queue, Tuning::SNAP).clamp(0., 1.);
        if button.is_positive() {
            drop_mark(ui, id.with("queue-mark"), button, button.height() * 0.5, t)
        }
        if !queue {
            self.v.queue_since = None
        }
        if !held {
            return;
        }
        self.v.song_drop = Some(if queue { (tr("Add to queue"), Icon::Queue) } else { (tr("Play"), Icon::Play) });
        self.v.drag_over_small = true;
        if let Some(songs) = ui.ctx.take_drop::<Carried>(a) {
            if queue { self.lands_in(button, "queue") } else { self.lands_in(art, "player") }
            if queue { self.queue_carried(ui.ctx, &songs, None) } else { self.play_carried(ui.ctx, &songs) }
        } else if queue && self.v.pane != Pane::Queue {
            let since = *self.v.queue_since.get_or_insert(ui.ctx.time);
            if ui.ctx.time - since > OPENS {
                self.v.queue_tab = 0;
                self.flip(Pane::Queue)
            }
        }
    }
    /// The preview of dragged songs. Let go of outside of the window, they leave their list.
    fn song_preview(&mut self, ctx: &mut Context, songs: Carried) {
        let Some(p) = ctx.input.pointer else { return };
        let leaves = songs.leaves().filter(|_| !ctx.screen.expand(OUTSIDE).contains(p));
        if leaves.is_some() && ctx.input.released && !ctx.input.canceled {
            if self.pending.is_none() {
                self.v.drag_home = None
            }
            if !songs.liked() {
                self.drop_selection(&songs);
                self.v.glide.by_hand = true;
                self.change(ctx, changes::Change::Remove(songs.list, songs.rows))
            } else if self.saved(&songs.tracks[0].uri) {
                self.like(ctx, &songs.tracks[0])
            }
            return self.land(ctx);
        }
        let t = &songs.tracks[0];
        let name = match songs.tracks.len() {
            1 if t.title.is_empty() => tr("Untitled").to_string(),
            1 => item_title(&t.uri, &t.title).to_string(),
            n => tf("{count} selected", &[("count", &n.to_string())]),
        };
        let gap = self.gap_says(ctx);
        let fits = gap.as_ref().is_some_and(|g| g.2);
        let (held, status, sign) = match (leaves, self.v.song_drop, &gap) {
            (Some(s), ..) => (Held::Leaves, s, Icon::Trash),
            (_, Some((s, sign)), _) => (Held::Joins, s, sign),
            (.., Some((s, sign, _))) => (Held::Rests, s.as_str(), *sign),
            _ => (Held::Rests, if songs.tracks.len() == 1 { t.artist_names.as_str() } else { "" }, Icon::Music),
        };
        // Over the library and the queue it is small, so that the names there can be read.
        let small = self.v.drag_in_library || self.v.drag_over_small;
        self.drag_plate(ctx, (p, songs.hold, small), held, (&t.art, false, Icon::Music), &name, (status, sign, fits && held == Held::Rests))
    }
    /// Floating preview that follows the pointer while a saveable card or a song is dragged.
    pub fn drag_preview(&mut self, ctx: &mut Context) {
        self.leave_gap(ctx);
        let songs = ctx.dragged::<Carried>();
        let item = ctx.dragged::<LibraryItem>();
        let outside = |p: Vec2| !ctx.screen.expand(OUTSIDE).contains(p);
        // Nothing has taken it if it is still there in the frame it is let go in.
        let left = ctx.input.released && !(songs.is_some() && ctx.input.pointer.is_some_and(outside));
        if songs.is_none() && item.is_none() || left {
            self.v.drag_since = None;
            return self.land(ctx);
        }
        if let Some(songs) = songs {
            return self.song_preview(ctx, songs);
        }
        let (Some(item), Some(p)) = (item, ctx.input.pointer) else { return };
        let already = self.saved(&item.uri);
        let over = self.v.library_drop_over;
        let status = if already {
            if item.kind == LibraryKind::Artist { tr("Following|done") } else { tr("Saved to Your Library") }.to_string()
        } else if over {
            if item.kind == LibraryKind::Artist { tr("Follow") } else { tr("Save") }.to_string()
        } else if item.subtitle.is_empty() {
            tr("Your Library").to_string()
        } else {
            coming::card_words(&item.uri, &item.subtitle)
        };
        let held = if over { Held::Joins } else { Held::Rests };
        let art = (&item.art, item.kind == LibraryKind::Artist, item_icon(&item));
        let sign = if already { Icon::Check } else { Icon::Plus };
        self.drag_plate(ctx, (p, PLATE_GRIP, false), held, art, item_title(&item.uri, &item.name), (&status, sign, already))
    }
    /// The plate with what is dragged, in the hand at `p` that took it at the point `hold`. It is made of what
    /// the menus of the version are made of, and has the color of what letting go does. `known` is what the
    /// library has already.
    fn drag_plate(&mut self, ctx: &mut Context, (p, hold, small): (Vec2, Vec2, bool), held: Held, (art, round, fallback): (&ImageSet, bool, Icon), name: &str, (status, sign, known): (&str, Icon, bool)) {
        ctx.cursor = rust_glass::context::Cursor::Grabbing;
        let s = ctx.screen;
        let since = self.v.drag_since.get_or_insert(ctx.time).to_bits();
        let mut toward = |what: &str, on: bool| ctx.animate_bool(Id::new((what, since)), on, Tuning::SNAP).clamp(0., 1.);
        let lift = toward("drag-lift", true);
        let (tile, signed) = (toward("drag-small", small), toward("drag-signed", held != Held::Rests));
        let out = toward("drag-out", !s.contains(p));
        let (lean, wide) = self.gap_lean(ctx, Rect::from_min_size(p - vec2(0., hold.y.clamp(10., PLATE.y - 10.)), PLATE));
        let (whole, h) = ((PLATE.x + 44. * wide).min((s.width() - 16.).max(140.)), PLATE.y);
        let w = lerp(whole, h + 34. * signed, tile);
        // It starts out where the row is. A row is longer than the plate, which comes into the hand then.
        let near = vec2(hold.x.clamp(14., whole - 14.), hold.y.clamp(10., h - 10.));
        let at = plate_at(p, hold.lerp(near, lift).lerp(PLATE_CORNER, tile), vec2(w, h), s, out).translate(vec2(0., lean));
        let p = landing::Plate { at, whole, tile, signed, held, art: art.clone(), round, icon: fallback, name: name.into(), status: status.into(), sign, known, speed: Vec2::ZERO };
        self.draw_plate(ctx, &p, 0., 1.);
        self.keep_plate(ctx, p)
    }
    /// Draws that plate, `cover` of the way to nothing but its cover, and as much of it as is `shown`.
    pub fn draw_plate(&mut self, ctx: &mut Context, p: &landing::Plate, cover: f32, shown: f32) {
        let landing::Plate { at: a, whole, tile, signed, held, round, sign, known, .. } = *p;
        let h = a.height();
        let s = (h / PLATE.y).min(1.);
        let layer = ctx.layer(Id::new("library-drag-preview"), Order::Tooltip);
        let mut ui = Ui::new(ctx, layer, Id::new("library-drag-preview"), a);
        ui.opacity = shown;
        let color = held.color(ui.ctx.negative());
        let corner = match css::skin() {
            Skin::Glass => self.look.radius.min(h * 0.5),
            Skin::Spotify => css::active().radius.map_or(6., |r| r.min(16.)) * s,
            Skin::Apple => 12. * s,
        };
        // Only glass is colored itself. The other two have plain plates with a colored sign.
        let liquid = css::skin() == Skin::Glass;
        let m = Material { tint: color.filter(|_| liquid).map(glass_tint), ..ui.ctx.theme.thick.over_text() };
        let mut g = Glass::new(a, Corner::Radius(corner), m).presence(shown * (1. - cover));
        ui.ctx.prepare_glass(Id::new("library-drag-glass"), &mut g, false);
        ui.painter().glass(&g);
        let side = h - 18. * s;
        self.cover(&mut ui, sub(a, 9. * s, 9. * s, side, side).lerp(&a, cover), &p.art, round, p.icon);
        let quiet = if known { accent_color() } else { MUTED };
        let (opacity, clip) = (ui.opacity, ui.clip);
        ui.opacity = opacity * (1. - 1.6 * tile).max(0.);
        ui.clip = clip.intersect(a);
        text(&mut ui, sub(a, PLATE_TEXT, 9., whole - 92., 20.), &p.name, 13.5, Weight::Semibold, WHITE);
        // On colored glass its own color would be hard to read, and so would a dark one on a plate of Spotify.
        let words = color.map_or(quiet, |c| match css::skin() {
            Skin::Glass => c.lerp(WHITE, 0.55),
            Skin::Spotify if c.luma() < 0.5 => c.lerp(WHITE, 0.35),
            _ => c,
        });
        text(&mut ui, sub(a, PLATE_TEXT, 29., whole - 92., 18.), &p.status, 12., Weight::Regular, words);
        ui.clip = clip;
        ui.opacity = opacity * lerp(1., signed, tile) * (1. - cover);
        let at = vec2(a.right() - 22., a.center().y);
        match color.filter(|_| !liquid) {
            Some(c) => {
                ui.painter().fill(Rect::from_center_size(at, Vec2::splat(22.)), Corner::Capsule, c);
                let ink = if css::apple() && c.luma() < 0.6 { always_white(ui.ctx) } else { ink_color() };
                ui.painter().icon(at, 13., sign, ink)
            }
            None => ui.painter().icon(at, 16., sign, words),
        }
    }
    /// The library column: the places, everything saved, and the settings.
    pub fn shelf(&mut self, ui: &mut Ui) {
        let a = ui.available();
        let w = a.width() - 32.;
        // A low window needs the room for the library. The rest is in reach from there or above
        // the page.
        let tall = a.height() >= TALL;
        self.v.liked_apart = tall;
        let round = self.nested(8., PLACE);
        let mut y = if tall { 8. } else { 10. };
        if tall {
            self.place_rows(ui, sub(a, 8., y, a.width() - 16., PLACE * 6.));
            y += PLACE * 6. + 8.;
            let b = sub(a, 8., a.height() - PLACE - 8., a.width() - 16., PLACE);
            let on = self.route == Route::Settings;
            let t = ui.ctx.animate_bool(ui.make_id("settings-on"), on, Tuning::SNAP).clamp(0., 1.);
            ui.painter().fill(b, round, accent_color().fade(0.16 * t));
            if place(ui, b, round, Icon::Gear, "Settings", on) {
                self.visit(Route::Settings)
            }
        } else {
            // The page of what was played leads to the numbers too.
            let places = [1, 3, 5, 6].map(|n| self.places()[n].clone());
            let at = sidebar_index(&self.route);
            let cell = (w - 12.) / 4.;
            for (n, (i, label, route)) in places.into_iter().enumerate() {
                let c = sub(a, 16. + n as f32 * (cell + 4.), y, cell, 48.);
                let (r, h) = hit(ui, label, c, tr(label));
                let t = ui.ctx.animate_bool(r.id.with("on"), at == sidebar_index(&route), Tuning::SNAP);
                let color = muted_color().lerp(WHITE, h.max(t));
                ui.painter().fill(c, 12., Color::white(0.13 * t + 0.07 * h * (1. - t)));
                ui.painter().icon(vec2(c.center().x, c.top() + 17.), 18., i, color);
                center(ui, sub(c, 1., 27., cell - 2., 16.), tr(label), 11.5, Weight::Medium, color);
                if r.clicked() {
                    self.visit(route)
                }
            }
            y += 56.
        }
        ui.painter().fill(sub(a, 16., y, w, 1.), 0., Color::white(0.1));
        y += LIBRARY_GAP - 8.;
        // The name of the list is a place too, the whole library on a page.
        let b = sub(a, 8., y, a.width() - 16., PLACE);
        let whole = self.route == Route::library();
        if !tall {
            let t = ui.ctx.animate_bool(ui.make_id("library-on"), whole, Tuning::SNAP).clamp(0., 1.);
            ui.painter().fill(b, round, accent_color().fade(0.16 * t));
        }
        self.library_line(ui, b, whole);
        y += PLACE + 6.;
        let kinds = self.kinds(ui, sub(a, 16., y, w, 28.));
        let bottom = a.bottom() - if tall { PLACE + 12. } else { 0. };
        self.items(ui, Rect { min: vec2(a.left(), a.top() + y + 8. + kinds), max: vec2(a.right(), bottom) }, false)
    }
    /// The name of the library, its search, order and the plus. The search opens in this line: the
    /// name leaves to the left, the magnifier goes after it and becomes the cross that ends the
    /// search, and the field grows in the room behind it.
    fn library_line(&mut self, ui: &mut Ui, a: Rect, whole: bool) {
        let on = self.v.library_search;
        let t = ui.ctx.animate_bool(ui.make_id("search-open"), on, Tuning::new(0.36, 1.)).clamp(0., 1.);
        let b = sub(a, 8., (PLACE - 28.) * 0.5, a.width() - 16., 28.);
        let w = b.width();
        // Whole pixels, so that all that moves keeps its distance.
        let ppp = ui.ctx.pixels_per_point;
        let gone = ((w - 92.) * t * ppp).round() / ppp;
        let name = place_moved(ui, a, self.nested(8., PLACE), Icon::Books, "Library", whole, (!on, gone, 1. - smoothstep(0.1, 0.75, t)));
        // The second click of a double click on the cross is not meant for the name that comes back.
        if name && t < 0.5 {
            self.visit(Route::library())
        }
        let find = sub(b, w - 92. - gone, 0., 28., 28.);
        let field = Rect { min: vec2(find.right() + 6., b.top() - 1.), max: vec2(b.left() + w - 66., b.bottom() + 1.) };
        self.library_field(ui, field, w - 100., t);
        if search_cross(ui, find, t, on) {
            self.search_library(ui.ctx, !on)
        }
        self.sort_button(ui, sub(b, w - 60., 0., 28., 28.), tr("Sort and view"));
        let plus = sub(b, w - 28., 0., 28., 28.);
        self.plus_target(ui, plus, 14.);
        if icon(ui, "create", self.gulped("plus", plus), Icon::Plus, tr("Create playlist or folder"), false) {
            self.popup(ui.ctx, Menu::Create)
        }
    }
    /// Corners of a line `inset` points inside a panel, around the same center as those of the panel.
    fn nested(&self, inset: f32, height: f32) -> f32 {
        (self.look.radius - inset).clamp(4., height * 0.5)
    }
    /// The places as lines. The mark of the open one slides from line to line, and to the library
    /// below them.
    fn place_rows(&mut self, ui: &mut Ui, a: Rect) {
        // A folder has a line of its own in the list.
        let at = sidebar_index(&self.route).filter(|n| (1..7).contains(n) || self.route == Route::library());
        let last = ui.make_id("place-last");
        if let Some(n) = at {
            ui.ctx.set(last, (n - 1) as f32 * PLACE + if n == 7 { LIBRARY_GAP } else { 0. })
        }
        let to: f32 = ui.ctx.get(last);
        let y = ui.ctx.animate(ui.make_id("place-at"), to, Tuning::SNAP);
        let shown = ui.ctx.animate_bool(ui.make_id("place-shown"), at.is_some(), Tuning::SNAP).clamp(0., 1.);
        let mark = sub(a, 0., y, a.width(), PLACE);
        let round = self.nested(8., PLACE);
        ui.painter().fill(mark, round, accent_color().fade(0.16 * shown));
        for (n, (i, label, route)) in self.places().into_iter().enumerate().take(7).skip(1) {
            let b = sub(a, 0., (n - 1) as f32 * PLACE, a.width(), PLACE);
            if label == "Liked Songs" {
                self.song_target(ui, b, round, &loved(), sub(b, 11., 8., 22., 22.));
            }
            if place(ui, b, round, i, label, at == Some(n)) {
                self.visit(route)
            }
        }
    }
    /// The search field of the library alone, which is `whole` points wide once `t` is 1.
    pub fn library_field(&mut self, ui: &mut Ui, a: Rect, whole: f32, t: f32) {
        if !self.v.library_search && t <= 0.001 {
            if !self.v.library_query.is_empty() {
                self.v.library_query.clear()
            }
            return;
        }
        let opacity = ui.opacity;
        ui.opacity = opacity * smoothstep(0.2, 0.7, t);
        // What fits once it is open, so that the hint stays the same while it grows.
        let hint = tr("Name or creator");
        let hint = if ui.ctx.measure(hint, 14., Weight::Regular).x <= whole - 28. { hint } else { tr("Search") };
        let theme = &mut ui.ctx.theme;
        let usual = (std::mem::replace(&mut theme.control_height, a.height()), std::mem::replace(&mut theme.body_size, 14.));
        let a = sub(a, 0., 0., a.width().max(30.), a.height());
        let r = ui.in_rect("library-find", a, |ui| ui.add(TextEdit::new(&mut self.v.library_query).hint(hint).width(a.width())));
        (ui.ctx.theme.control_height, ui.ctx.theme.body_size) = usual;
        ui.opacity = opacity;
        ui.ctx.access_label(r.id, tr("Library search"));
        if std::mem::take(&mut self.v.library_focus) {
            ui.ctx.set_focus(Some(r.id))
        }
        // On its way out it takes nothing in.
        if !self.v.library_search {
            if r.focused {
                ui.ctx.set_focus(None)
            }
            return;
        }
        self.v.library_typing = r.focused;
        self.v.editing |= r.focused
    }
    /// Opens or closes the search of the library alone. It leaves the page next to it as it is.
    pub fn search_library(&mut self, ctx: &mut Context, on: bool) {
        self.v.library_search = on;
        self.v.library_focus = on;
        // It looks into folders, and gets another chance with those that did not load.
        self.errors.retain(|r, _| !matches!(r, Route::Library(u) if !u.is_empty()));
        // The words leave together with the field.
        if on {
            self.v.library_query.clear()
        }
        self.v.found = Default::default();
        if !on && std::mem::take(&mut self.v.library_typing) {
            ctx.set_focus(None)
        }
    }
    pub fn sort_id() -> Id {
        Id::new("library-sort")
    }
    pub fn sort_button(&mut self, ui: &mut Ui, a: Rect, label: &str) {
        self.v.library_sort = a;
        let on = ui.ctx.popup_open(Self::sort_id());
        if icon(ui, "sort", a, Icon::Sort, label, on) {
            ui.ctx.toggle_popup(Self::sort_id())
        }
    }
    /// Sort orders, and views of the column. It stays open, so they can be tried one after another.
    pub fn library_menu(&mut self, ctx: &mut Context) {
        let anchor = std::mem::take(&mut self.v.library_sort);
        if anchor.width() < 1. && ctx.popup_open(Self::sort_id()) {
            ctx.set_popup(Self::sort_id(), false)
        }
        // Next to the column, or it would cover what it sorts.
        let at = (!self.v.rail && !css::apple()).then(|| vec2(self.v.library_edge.right(), anchor.top()));
        rust_glass::widgets::popup::popup_at(ctx, Self::sort_id(), anchor, at, 208., |ui| {
            let title = |ui: &mut Ui, s: &str| {
                let a = row(ui, 28.);
                text(ui, sub(a, 12., 2., a.width() - 24., 26.), s, 12.5, Weight::Semibold, MUTED)
            };
            let before = (self.extra.library_sort, self.extra.library_view);
            title(ui, tr("Sort by"));
            for (sort, label) in LibrarySort::ALL {
                if ui.add(MenuItem::new(tr(label)).checked(sort == before.0)).clicked() {
                    self.extra.library_sort = sort
                }
            }
            // The page of the library is always a grid.
            if !self.v.rail && !css::apple() {
                title(ui, tr("View as"));
                for (view, label, _) in LibraryView::ALL {
                    if ui.add(MenuItem::new(tr(label)).icon(view.icon()).checked(view == before.1)).clicked() {
                        self.extra.library_view = view
                    }
                }
            }
            if before != (self.extra.library_sort, self.extra.library_view) {
                self.save()
            }
        })
    }
    /// Filters for the kinds the library has, in as many lines as they need. Returns their height.
    pub fn kinds(&mut self, ui: &mut Ui, a: Rect) -> f32 {
        let size = 12.5;
        // The chosen one stays even when nothing is left of its kind, so it can be turned off.
        let all = self.library();
        let shown: Vec<usize> = (0..KINDS.len()).filter(|k| self.v.kind == Some(*k) || all.iter().any(|i| fits(i, *k))).collect();
        let words: Vec<f32> = shown.iter().map(|k| ui.ctx.measure(tr(KINDS[*k]), size, Weight::Semibold).x).collect();
        let spare = (a.width() + 4. - words.iter().map(|w| w + 4.).sum::<f32>()) / words.len().max(1) as f32;
        let pad = if spare < 14. { 22. } else { spare.min(28.) };
        let widths: Vec<f32> = words.iter().map(|w| w + pad).collect();
        let at = flow(&widths, 4., a.width());
        let items: Vec<_> = shown.iter().enumerate().map(|(n, i)| (sub(a, at[n].0, at[n].1 as f32 * 32., widths[n], 28.), tr(KINDS[*i]))).collect();
        let on = shown.iter().position(|i| self.v.kind == Some(*i));
        if let Some(n) = ui.in_rect("kinds", a, |ui| choose(ui, Choices::Chips, &items, size, on)) {
            self.v.kind = (on != Some(n)).then_some(shown[n])
        }
        28. + 32. * at.last().map_or(0, |p| p.1) as f32
    }
    pub fn items(&mut self, ui: &mut Ui, a: Rect, rail: bool) {
        let route = Route::library();
        let line = sub(a, 16., 4., a.width() - 32., 36.);
        let Some(items) = self.found(rail) else {
            if self.errors.contains_key(&route) {
                if !rail {
                    text(ui, line, tr("Couldn’t load your library"), 13., Weight::Regular, MUTED);
                }
                if icon(ui, "again", sub(a, a.width() * 0.5 - 18., 40., 36., 36.), Icon::Repeat, tr("Try again"), false) {
                    self.reload(route)
                }
            } else {
                ui.in_rect("wait", a.shrink2(vec2(16., 4.)), |ui| {
                    spinner(ui, sub(a, 16., 18., 22., 22.).center(), 1.)
                });
            }
            return;
        };
        if items.is_empty() {
            let q = self.library_filter().trim();
            let what = match self.v.kind {
                None => tr("Nothing").to_string(),
                Some(k) => {
                    let kind = tr(KINDS[k]);
                    let kind = if i18n::current() == Language::English { kind.to_lowercase() } else { kind.to_string() };
                    tf("No {kind}", &[("kind", &kind)])
                }
            };
            let s = if q.is_empty() {
                tf("{what} in your library yet", &[("what", &what)])
            } else {
                tf("{what} in your library for “{q}”", &[("what", &what), ("q", q)])
            };
            text(ui, line, &s, 13., Weight::Regular, MUTED);
            return;
        }
        let (items, deep) = self.unfolded(ui.ctx, items);
        let held = playback::songs_held(ui.ctx);
        let (sort, view) = (self.extra.library_sort, self.extra.library_view);
        let (item, rail_item) = if css::spotify() { (64., 64.) } else { (ITEM, RAIL_ITEM) };
        let (shape, h, cols) = match view {
            _ if rail => (Shape::Cover(rail_item - if css::spotify() { 16. } else { 8. }), rail_item, 1),
            LibraryView::CompactList => (Shape::Line, LINE, 1),
            LibraryView::CompactGrid => {
                let w = a.width() - 24.;
                let cols = (w / (SMALL_COVER + 8.)).round().max(2.) as usize;
                (Shape::Cover(w / cols as f32 - 8.), w / cols as f32, cols)
            }
            _ => (Shape::Row, item, 1),
        };
        self.v.shelf_row = self.v.shelf_row.min(items.len() - 1);
        let mut moved = None;
        ui.in_rect("list", a, |ui| {
            ui.spacing = 0.;
            let grid = !rail && view == LibraryView::Grid;
            let key = ui.make_id("filter");
            let now = if rail { Id::new(sort) } else { Id::new((self.v.kind, self.library_filter(), sort, view)) };
            if ui.ctx.try_get::<Id>(key) != Some(now) {
                ui.ctx.set(key, now);
                set_scroll_offset(ui, if grid { "covers" } else { "items" }, Vec2::ZERO);
                self.v.shelf_row = 0
            }
            if !grid {
                let seat = |i: &LibraryItem| Id::new(("library-seat", &i.uri));
                let place = Id::new((now, rail, cols));
                self.v.library_seats.begin(ui.ctx, place, glide::sign([(Rc::as_ptr(&items) as usize, items.len())].iter()), || items.iter().map(seat).collect())
            }
            if grid {
                ScrollArea::new().id("covers").content_width(a.width() - 32.).fade(8., 24.).insets(6., 16.).drag_scroll(held).show(ui, |ui| self.covers(ui, &items, COVER));
                return;
            }
            let lines = items.len().div_ceil(cols);
            ScrollArea::new().id("items").fade(8., 24.).insets(0., 12.).drag_scroll(held).show_rows(ui, h, lines, |ui, range| {
                let all = row(ui, h * range.len() as f32);
                let top = all.top() - h * range.start as f32;
                // Those that are on their way out of view, or into it, are seen as well.
                let spare = self.v.library_seats.spare();
                for line in range.start.saturating_sub(spare)..(range.end + spare).min(lines) {
                    let b = rect(all.left(), top + h * line as f32, all.width(), h);
                    for n in line * cols..((line + 1) * cols).min(items.len()) {
                        let c = if cols > 1 { sub(b, 12. + (n % cols) as f32 * h, 0., h, h) } else { b.shrink2(vec2(8., 0.)) };
                        let place = |n: usize| vec2((n % cols) as f32 * h, (n / cols) as f32 * h);
                        let (off, shown) = self.v.library_seats.seat(ui.ctx, Id::new(("library-seat", &items[n].uri)), place(n), h, place);
                        let mut c = c.translate(off);
                        if spare > 0 && !c.intersects(&ui.clip) && !range.contains(&line) {
                            continue;
                        }
                        let inside = deep.get(n).copied().unwrap_or(0) as f32;
                        if inside > 0. && cols > 1 || inside > 0. && rail {
                            // Covers say with what lies behind them that they are in the folder.
                            ui.painter().fill(c, 8., Color::white(0.06 * shown))
                        } else {
                            c.min.x += folders::INSIDE * inside
                        }
                        let (old, clip) = (ui.opacity, ui.clip);
                        ui.opacity = old * shown;
                        if inside > 0. {
                            ui.opacity *= self.v.folders.shown;
                            if cols == 1 {
                                // The folder lets it out as far as those below it have made room.
                                let y = |m: usize| top + place(m).y + self.v.library_seats.way(ui.ctx, Id::new(("library-seat", &items[m].uri)), place(m), h, place).y;
                                let (above, below) = folders::between(&deep, n);
                                let (from, to) = (above.map_or(clip.top(), |m| y(m) + h), below.map_or(clip.bottom(), y));
                                ui.clip.min.y = clip.top().max(from);
                                ui.clip.max.y = clip.bottom().min(to).max(ui.clip.top())
                            }
                        }
                        let step = self.item(ui, c, &items[n], n, shape, cols);
                        (ui.opacity, ui.clip) = (old, clip);
                        if let Some(step) = step {
                            let next = n.saturating_add_signed(step).min(items.len() - 1);
                            self.v.shelf_row = next;
                            ui.ctx.set_focus(Some(ui.make_id(("item", &items[next].uri))));
                            moved = Some((next / cols) as f32 * h)
                        }
                    }
                }
            });
            if let Some(y) = moved {
                let at = scroll_offset(ui, "items").y;
                let lo = (y + h * 2. - a.height()).max(0.).min(y);
                scroll_to(ui, "items", vec2(0., at.clamp(lo, y)))
            }
        })
    }
    /// One library entry in `c`, with `cols` of them in a line. Returns a step when the arrow keys
    /// leave it.
    fn item(&mut self, ui: &mut Ui, c: Rect, i: &LibraryItem, n: usize, shape: Shape, cols: usize) -> Option<isize> {
        let id = ui.make_id(("item", &i.uri));
        let display = item_title(&i.uri, &i.name);
        self.v.right_targets.push((c, Menu::library_item(i)));
        let r = ui.interact(id, c, Sense::Click);
        if let Some(node) = ui.access(id, rust_glass::accessibility::Role::Button, c) {
            node.label(display);
        }
        if n == self.v.shelf_row {
            ui.focusable(id)
        }
        let h = ui.ctx.animate_bool(id.with("hover"), r.hovered, Tuning::SNAP);
        let route = item_route(i);
        let open = route.as_ref().is_some_and(|x| x.uri() == self.route.uri());
        let t = ui.ctx.animate_bool(id.with("on"), open, Tuning::SNAP);
        let plays = self.audio.is_context_active(route.as_ref().map_or(&i.uri, |r| r.uri()));
        let flat = css::spotify();
        let round = if flat { 6. } else { self.nested(8., PLACE) };
        ui.painter().fill(c, round, Color::white(0.14 * t + 0.07 * h * (1. - t)));
        let art = match shape {
            Shape::Cover(z) => Rect::from_center_size(c.center(), Vec2::splat(z)),
            // A line of text has none, so they go into its name.
            Shape::Line => sub(c, 8., 0., c.height(), c.height()),
            Shape::Row => {
                let z = if flat { 48. } else { 36. };
                sub(c, 8., (c.height() - z) * 0.5, z, z)
            }
        };
        self.song_target(ui, c, round, i, art);
        let art = self.gulped(&i.uri, art);
        let color = if plays { accent_color() } else { WHITE };
        let line = item_line(i);
        match shape {
            Shape::Cover(_) => {
                self.item_art(ui, art, i);
                if plays {
                    let m = Rect::from_center_size(art.max - vec2(9., 9.), vec2(20., 20.));
                    ui.painter().fill(m, 6., ink_color().fade(0.9));
                    bars(ui, m.center(), 11., self.audio.is_on())
                }
                if r.hovered && cols > 1 {
                    tooltip(ui.ctx, id, c, display)
                } else if r.hovered {
                    beside(ui, id, c, display)
                }
            }
            Shape::Row => {
                let (x, name, weight, small) = if flat { (68., 16., Weight::Regular, 14.) } else { (54., 14.5, Weight::Semibold, 12.5) };
                let mid = c.height() * 0.5;
                self.item_art(ui, art, i);
                let w = c.width() - x - if plays { 32. } else { 8. };
                // Without a second line the name sits in the middle.
                let y = if line.is_empty() && !i.pinned { mid - 11. } else { mid - 19. };
                text(ui, sub(c, x, y, w, 21.), display, name, weight, color);
                let pin = if i.pinned { 16. } else { 0. };
                if i.pinned {
                    ui.painter().icon(vec2(c.left() + x + 6., c.top() + mid + 10.), 13., if flat { Icon::Pinned } else { Icon::Pin }, accent_color())
                }
                text(ui, sub(c, x + pin, mid + 1., w - pin, 18.), &line, small, Weight::Regular, MUTED)
            }
            Shape::Line => {
                let w = c.width() - 16. - if plays || i.pinned { 24. } else { 0. };
                let name = ui.ctx.measure(display, 14., Weight::Semibold).x + 10.;
                text(ui, sub(c, 8., 0., w, c.height()), display, 14., Weight::Semibold, color);
                // Less than this holds no word.
                if w - name > 40. {
                    text(ui, sub(c, 8. + name, 0.5, w - name, c.height()), &line, 12.5, Weight::Regular, MUTED)
                }
                if i.pinned && !plays {
                    ui.painter().icon(vec2(c.right() - 16., c.center().y), 13., if css::spotify() { Icon::Pinned } else { Icon::Pin }, accent_color())
                }
            }
        }
        if plays && !matches!(shape, Shape::Cover(_)) {
            bars(ui, vec2(c.right() - 18., c.center().y), 14., self.audio.is_on())
        }
        ui.focus_ring(id, c.shrink(3.), 10.);
        if r.hovered {
            ui.ctx.cursor = rust_glass::context::Cursor::Pointer
        }
        if r.clicked() {
            self.v.shelf_row = n;
            match route {
                Some(route) => self.navigate_side(route, 7 + n),
                None => self.open(ui.ctx, &i.uri),
            }
        } else if r.secondary_clicked {
            self.popup(ui.ctx, Menu::library_item(i))
        }
        if !r.focused {
            return None;
        }
        let line = cols as isize;
        let keys = [(Key::Down, line), (Key::Up, -line), (Key::Right, 1), (Key::Left, -1)];
        let keys = &keys[..if cols > 1 { 4 } else { 2 }];
        keys.iter().find(|(k, _)| ui.ctx.input.take_key(*k)).map(|(_, step)| *step)
    }
    fn item_art(&mut self, ui: &mut Ui, a: Rect, i: &LibraryItem) {
        if i.kind == LibraryKind::Folder {
            folder_art(ui, a)
        } else {
            self.cover(ui, a, &i.art, i.kind == LibraryKind::Artist, item_icon(i))
        }
    }
    /// The library folded to covers. A press on its edge opens it again.
    pub fn rail(&mut self, ui: &mut Ui) {
        let a = ui.available();
        let at = sidebar_index(&self.route);
        self.v.liked_apart = true;
        let round = self.nested((a.width() - 44.) * 0.5, 34.);
        let line = |ui: &mut Ui, y: f32, i: Icon, label: &'static str, on: bool| {
            let b = sub(a, a.width() * 0.5 - 22., y, 44., 34.);
            let (r, h) = hit(ui, label, b, tr(label));
            let t = ui.ctx.animate_bool(r.id.with("on"), on, Tuning::SNAP);
            ui.painter().fill(b, round, Color::white(0.07 * h * (1. - t)));
            ui.painter().fill(b, round, accent_color().fade(0.16 * t));
            ui.painter().icon(b.center(), 19., i, place_color(i, h, t));
            if r.hovered {
                beside(ui, r.id, b, tr(label))
            }
            r.clicked()
        };
        let mut y = 12.;
        for (n, (i, label, route)) in self.places().into_iter().enumerate().skip(1) {
            if label == "Liked Songs" {
                let b = sub(a, a.width() * 0.5 - 22., y, 44., 34.);
                self.song_target(ui, b, round, &loved(), b.shrink2(vec2(5., 0.)));
            }
            if line(ui, y, i, label, at == Some(n)) {
                self.visit(route)
            }
            y += 36.
        }
        let mut bottom = a.bottom();
        if a.height() >= TALL {
            if line(ui, a.height() - 46., Icon::Gear, "Settings", self.route == Route::Settings) {
                self.visit(Route::Settings)
            }
            bottom -= 50.
        }
        self.items(ui, Rect { min: vec2(a.left(), a.top() + y + 8.), max: vec2(a.right(), bottom) }, true)
    }
    /// The library as covers, for people who search by eye. It follows the filters of the column.
    pub fn library_page(&mut self, ui: &mut Ui, route: &Route) {
        ui.spacing = 0.;
        let root = route.uri().is_empty();
        // A folder in a folder is only named on the page it was opened from.
        let folder = self.pages.iter().find_map(|(r, p)| match (r, p.as_ref()) {
            (Route::Library(_), Page::Library(l)) => l.items.iter().find(|i| i.uri == route.uri()),
            _ => None,
        });
        let name = folder.map_or_else(|| tr("Library").to_string(), |i| item_title(&i.uri, &i.name).to_string());
        page_title(ui, &name);
        ui.space(12.);
        if root && self.v.rail {
            let a = Rect::from_min_size(ui.next_pos(), vec2(ui.available_width(), 32.));
            let kinds = self.kinds(ui, sub(a, 0., 0., (a.width() - 80.).min(480.), 28.));
            row(ui, kinds);
            self.sort_button(ui, sub(a, a.width() - 68., -2., 32., 32.), tr("Sort"));
            let plus = sub(a, a.width() - 32., -2., 32., 32.);
            self.plus_target(ui, plus, 16.);
            if icon(ui, "create", self.gulped("plus", plus), Icon::Plus, tr("Create playlist or folder"), false) {
                self.popup(ui.ctx, Menu::Create)
            }
            ui.space(16.);
        }
        let (kind, q) = if root { (self.v.kind, self.library_filter().to_owned()) } else { (None, String::new()) };
        let items = self.sorted(2, route, kind, q).unwrap_or_default();
        if items.is_empty() {
            let (title, hint) = if root {
                (tr("Nothing here"), tr("Choose another filter, or clear the search"))
            } else {
                (tr("This folder is empty"), tr("Move playlists here from their menu"))
            };
            state(ui, if root { Icon::Books } else { Icon::Folder }, title, hint, None);
            return;
        }
        self.covers(ui, &items, self.look.card)
    }
    /// Covers about `wish` wide with their names below, as many in a line as fit.
    pub fn covers(&mut self, ui: &mut Ui, items: &[LibraryItem], wish: f32) {
        let w = self.grid_width(ui);
        let gap = self.look.space;
        let cols = model::tiles(w, wish, gap).0;
        let top = ui.next_pos();
        let seat = |i: &LibraryItem| Id::new(("cover-seat", &i.uri));
        let mut seats = self.v.cover_seats.remove(&(wish as u32)).unwrap_or_default();
        seats.begin(ui.ctx, Id::new((cols, w as u32)), glide::sign(items.iter().map(|i| &i.uri)), || items.iter().map(seat).collect());
        let opacity = ui.opacity;
        for (n, b) in self.grid_cells(ui, items.len(), w, cols, vec2(gap, gap + 2.), |z| z + 46.) {
            let z = b.width();
            let i = &items[n];
            let (dx, dy) = (z + gap, b.height() + gap + 2.);
            let (off, shown) = seats.seat(ui.ctx, seat(i), b.min - top, dy, |n| vec2((n % cols) as f32 * dx, (n / cols) as f32 * dy));
            let b = b.translate(off);
            ui.opacity = opacity * shown;
            if i.kind == LibraryKind::Folder && playback::songs_held(ui.ctx) {
                self.song_target(ui, b.expand(4.), 10., i, sub(b, 0., 0., z, z));
            }
            if i.kind != LibraryKind::Folder {
                self.song_target(ui, b.expand(4.), 10., i, sub(b, 0., 0., z, z));
                self.tile(ui, ("tile", &i.uri), b, &item_card(i), Menu::library_item(i));
                continue;
            }
            let title = item_title(&i.uri, &i.name);
            let (r, h) = hit(ui, ("tile", &i.uri), b, title);
            self.v.right_targets.push((b, Menu::library_item(i)));
            folder_art(ui, sub(b, 0., 0., z, z));
            text(ui, sub(b, 1., z + 7., z - 2., 21.), title, 14.5, Weight::Semibold, WHITE.lerp(accent_color(), h));
            text(ui, sub(b, 1., z + 27., z - 2., 19.), &item_line(i), 13., Weight::Regular, MUTED);
            if r.clicked() {
                self.go(Route::Library(i.uri.clone()))
            } else if r.secondary_clicked {
                self.popup(ui.ctx, Menu::library_item(i))
            }
        }
        ui.opacity = opacity;
        self.v.cover_seats.insert(wish as u32, seats);
    }
    pub fn current(&self, u: &str) -> bool {
        self.audio.now_playing.as_ref().is_some_and(|t| t.uri == u)
    }
    pub fn playing(&self, u: &str) -> bool {
        // The one whose page is still on its way takes over from the one before it.
        if let Some(next) = &self.v.pending_play {
            return canonical_uri(next.uri()) == canonical_uri(u);
        }
        self.audio.is_on() && (self.current(u) || self.audio.is_context_active(u))
    }
    /// Pressing this row pauses or resumes instead of starting over.
    fn is_here(&self, u: &str, t: &Track, _idx: usize) -> bool {
        self.current(&t.uri) && self.audio.context_uri == u
    }
    pub fn play_index(&mut self, name: &str, u: &str, ts: &[Track], idx: usize, now: f64) {
        if ts.get(idx).is_none_or(|t| self.track_blocked(t)) {
            return;
        }
        if own_files::is_away(u, &ts[idx]) {
            return self.tell_away(&ts[idx]);
        }
        if self.is_here(u, &ts[idx], idx) {
            if self.v.recent_start.as_ref().is_some_and(|(uri, at)| uri == &ts[idx].uri && now - *at < 0.45) {
                return;
            }
            self.toggle()
        } else {
            self.v.recent_start = Some((ts[idx].uri.clone(), now));
            if u.is_empty() {
                // Results of a search only share a word in their names. Alone, the song is followed
                // by music like it.
                self.single(&ts[idx])
            } else {
                self.start(name, u, ts, idx)
            }
        }
    }
    pub fn selected_tracks_in(&self, list: &Rows) -> Vec<Track> {
        if self.v.selected_tracks.is_empty() {
            return Vec::new();
        }
        let len = list.order.map_or(list.tracks.len(), |o| o.len().min(list.tracks.len()));
        let mut out = Vec::new();
        for i in 0..len {
            let src = list.order.map_or(i, |o| o.get(i).copied().unwrap_or(i));
            if let Some(t) = list.tracks.get(src) {
                if self.v.selected_tracks.contains(&t.uri) {
                    out.push(t.clone());
                }
            }
        }
        out
    }

    pub fn clear_track_selection(&mut self) {
        self.v.selecting = false;
        self.v.selected_tracks.clear();
        self.v.selection_uri.clear();
        self.v.selection_anchor = None;
    }

    pub fn click_track_row_selection(&mut self, ui: &mut Ui, list: &Rows, display_index: usize, shift: bool) {
        let key = canonical_uri(list.uri);
        if !self.v.selecting || self.v.selection_uri != key {
            self.v.selecting = true;
            self.v.selection_uri = key;
            self.v.selected_tracks.clear();
            self.v.selection_anchor = None;
        }
        let len = list.order.map_or(list.tracks.len(), |o| o.len().min(list.tracks.len()));
        let idx_at = |i: usize| list.order.map_or(i, |o| o.get(i).copied().unwrap_or(i));
        let at = |i: usize| list.tracks.get(idx_at(i));
        if shift {
            if let Some(anchor) = self.v.selection_anchor {
                let (a, b) = if anchor <= display_index {
                    (anchor, display_index)
                } else {
                    (display_index, anchor)
                };
                for i in a..=b.min(len.saturating_sub(1)) {
                    if let Some(t) = at(i).filter(|t| picking::pickable(list, t)) {
                        self.v.selected_tracks.insert(t.uri.clone());
                    }
                }
                self.v.selection_anchor = Some(display_index);
                ui.ctx.request_repaint();
                return;
            }
        }
        if let Some(t) = at(display_index).filter(|t| picking::pickable(list, t)) {
            if !self.v.selected_tracks.remove(&t.uri) {
                self.v.selected_tracks.insert(t.uri.clone());
            }
            self.v.selection_anchor = Some(display_index);
            ui.ctx.request_repaint();
        }
    }

    pub fn rows(&mut self, ui: &mut Ui, list: Rows) {
        // Mixed lists have tempos and transitions between their songs.
        if css::apple() && !self.mixes(list.uri) {
            return self.rows_apple(ui, list);
        }
        let (w, h) = (ui.available_width(), self.look.row);
        let ts = list.tracks;
        let len = list.order.map_or(ts.len(), |o| o.len().min(ts.len()));
        let mix = self.mixes(list.uri);
        if mix {
            self.want_tempos(list.uri, ts.len(), ts.iter().map(|t| t.uri.as_str()))
        }
        let flat = css::spotify();
        self.answer_rows(ui, &list);
        let choosing = self.choosing(&list);
        let time_x = w - 92.;
        let text_x = if list.art { 46. + h } else { 46. };
        let table = self.table(ui, &list, text_x, time_x - 40.);
        let title_w = table.title;
        self.table_head(ui, &list, &table, text_x, time_x);
        let full = ui.opacity;
        if let Some((there, below)) = self.v.rows_in.take() {
            ui.opacity *= there;
            ui.space(below)
        }
        let n = list.limit.min(len);
        // Between two songs there is their transition.
        let step = h + if mix { mixer::GAP } else { 0. };
        let area = row(ui, step * n as f32);
        // Only rows in view are laid out, so three thousand cost the same as twenty.
        let first = ((ui.clip.top() - area.top()) / step).floor().max(0.) as usize;
        let last = (((ui.clip.bottom() - area.top()) / step).ceil().max(0.) as usize).min(n);
        self.want_facts(ui, &list, &table.cells, first..last);
        let opacity = ui.opacity;
        self.jump_into(ui, &list, n, |i| area.top() + step * i as f32 + h * 0.5);
        let places = self.row_places(ui, &list, area, step, n, first..last);
        let slot = self.row_slot(ui, &list, area, step, n);
        let (enabled, layer) = (ui.enabled, ui.layer);
        for place in places {
            let i = place.i;
            ui.layer = layer;
            let src = list.order.map_or(i, |o| o.get(i).copied().unwrap_or(i));
            // One that leaves is not in the list any more, and only looks as it did there.
            let live = place.gone.is_none();
            let Some(t) = place.gone.as_ref().or_else(|| ts.get(src)) else { continue };
            let id = ui.make_id((if live { "row" } else { "row-gone" }, list.limit, i, &t.uri));
            ui.enabled = enabled && live;
            let targets = self.v.right_targets.len();
            let aside = if live { self.row_aside(ui, id, i, slot, mix) } else { 0. };
            let b = sub(area, 0., place.y + aside, w, if flat { h } else { h - 2. });
            self.lifted_row(ui, id.with("lifted"), b, if flat { 4. } else { h * 0.24 }, place.lift);
            self.jump_light(ui, i, t, b, if flat { 4. } else { h * 0.24 });
            self.clip_light(ui, t, b, if flat { 4. } else { h * 0.24 });
            let mid = |x: f32, w: f32| sub(b, x, 0., w, b.height());
            let source = list.own.filter(|_| live).and_then(|l| l.uids.get(src).filter(|x| !x.is_empty()).map(|x| (list.uri.to_owned(), x.clone())));
            self.v.right_targets.push((b, Menu::track(t.clone(), source.clone())));
            let name = if t.title.is_empty() {
                tr("Untitled")
            } else {
                item_title(&t.uri, &t.title)
            };
            // Up to the next song, so that the pointer is never between two of them.
            let all = if flat || mix { b } else { sub(b, 0., -1., w, h) };
            let (r, _) = hit(ui, id, all, name);
            if live && ui.ctx.shows_focus(r.id) {
                self.v.key_row = Some((ui.ctx.frame, b.center()))
            }
            let from = if list.art { (if flat { 46. } else { 42. }) - PLATE_ART } else { text_x - PLATE_TEXT };
            let carried = live && self.carry_song(ui, &r, &list, src, from);
            ui.opacity = opacity * place.opacity() * self.row_there(ui, r.id, carried) * own_files::shown(list.uri, t);
            if live {
                self.taste_row(ui, id, &t.uri, b, if flat { 4. } else { h * 0.24 });
            }
            let menu_open = matches!(&self.v.menu, Some(Menu::Song(song, _)) if song.uri == t.uri);
            let inside = live && (ui.ctx.dragged_id().is_none() && (r.hovered || self.over(ui, all)) || menu_open);
            let hover = ui.ctx.animate_bool(id.with("inside"), inside, Tuning::SNAP);
            // It comes at once and leaves slowly, which looks calm while the pointer goes over the songs.
            let light = ui.ctx.animate_bool(id.with("light"), inside, Tuning::new(if inside { 0.16 } else { 0.5 }, 1.));
            let on = self.current(&t.uri);
            let pickable = picking::pickable(&list, t);
            let picked = choosing && pickable && self.v.selected_tracks.contains(&t.uri);
            let marked = ui.ctx.animate_bool(id.with("mark"), choosing && pickable, Tuning::SNAP).clamp(0., 1.);
            let check = ui.ctx.animate_bool(id.with("picked"), picked, picking::mark_motion());
            if flat {
                let base = Color::white(0.1 * light);
                ui.painter().fill(b, 4., base.lerp(accent_color().fade(0.2), check.clamp(0., 1.)));
            } else {
                let base = Color::white(0.075 * light).lerp(accent_color().fade(0.13), if on { 1. } else { 0. });
                ui.painter().fill(b, h * 0.24, base.lerp(accent_color().fade(0.16), check.clamp(0., 1.)));
            }
            let index = mid(0., 42.);
            picking::mark(ui, index.center(), marked, check, hover, WHITE);
            let (whole, there) = (ui.opacity, 1. - marked);
            ui.opacity = whole * there;
            if hover > 0.01 && there > 0.01 {
                let glyph = if self.audio.is_on() && self.is_here(list.uri, t, i) { Icon::Pause } else { Icon::Play };
                ui.painter().icon(index.center(), 15., glyph, WHITE.fade(hover));
            }
            if on && hover < 0.99 && there > 0.01 {
                let old = ui.opacity;
                ui.opacity *= 1. - hover;
                bars(ui, index.center(), 15., self.audio.is_on());
                ui.opacity = old;
            } else if hover < 0.99 && there > 0.01 {
                center(ui, index, &(i + 1).to_string(), if flat { 14.5 } else { 13. }, Weight::Regular, muted_color().fade(1. - hover));
            }
            ui.opacity = whole;
            if list.art {
                let z = if flat { 40. } else { h - 10. };
                self.cover(ui, sub(b, if flat { 46. } else { 42. }, (b.height() - z) * 0.5, z, z), &t.art, false, Icon::Music);
            }
            let artists = !t.artist_names.is_empty();
            let y = b.height() * 0.5;
            let title = sub(b, text_x, if artists { y - 20. } else { y - 11. }, title_w, 22.);
            let (size, weight) = if flat { (14.5, Weight::Regular) } else { (14.5, Weight::Semibold) };
            let noted = self.note_on(&list, src).is_some();
            let comes = self.note_comes(ui, id, noted);
            let title = Rect { max: vec2(title.right() - 24. * comes.min(1.), title.bottom()), ..title };
            text(ui, title, name, size, weight, if on { accent_color() } else { WHITE });
            if comes > 0.01 {
                let wide = ui.ctx.measure(name, size, weight).x.min(title.width());
                self.note_mark(ui, id, vec2(title.left() + wide + 5., title.center().y), comes, &list, src, MUTED);
            }
            let mut on_artist = false;
            if artists {
                let mut artists_x = text_x;
                if self.downloads.has_track(&t.uri) {
                    let mut p = ui.painter();
                    download_glyph(
                        &mut p,
                        vec2(b.left() + artists_x + 7., b.top() + y + 9.),
                        7.,
                        SPOTIFY_GREEN,
                        text_color(),
                    );
                    artists_x += 20.;
                }
                if t.explicit {
                    artists_x += explicit_badge(ui, sub(b, artists_x, y, 17., 18.));
                }
                let artists_w = (title_w - (artists_x - text_x)).max(10.);
                on_artist = self.artist_line(ui, id.with("by"), sub(b, artists_x, y, artists_w, 18.), t, 12.2);
            }
            // The player passes over what it cannot play.
            let later = (i + 1..n).filter(|_| mix && live && t.is_playable()).filter_map(|n| ts.get(list.order.map_or(n, |o| o[n])));
            if let Some(next) = later.into_iter().find(|t| t.is_playable() && !self.track_blocked(t)) {
                // Where a song is held there will be two others in its place.
                let parts = ui.ctx.animate_bool(id.with("parts"), slot == Some(i + 1), Tuning::SNAP).clamp(0., 1.);
                let whole = ui.opacity;
                ui.opacity *= 1. - 0.7 * parts;
                self.transition_chip(ui, id.with("transition"), sub(area, if flat { 46. } else { 42. }, place.y + h + aside * (1. - parts), w - 46., mixer::GAP), list.uri, [t, next]);
                ui.opacity = whole
            }
            let on_album = self.song_cells(ui, id, b, t, &table.cells, MUTED);
            self.heart(ui, id.with("like"), sub(b, time_x - 34., y - 17., 34., 34.), t, hover);
            let time = if t.duration_ms == 0 {
                "–".into()
            } else if flat && mix {
                format_ms(t.duration_ms.saturating_add(500))
            } else {
                format_ms(t.duration_ms)
            };
            right(ui, mid(time_x, 50.), &time, 12.2, Weight::Regular, MUTED);
            let old = ui.opacity;
            ui.opacity *= hover;
            let dots = icon(ui, id.with("dots"), sub(b, w - 38., y - 17., 34., 34.), Icon::Ellipsis, tr("Song options"), false);
            ui.opacity = old;
            if !live {
                self.v.right_targets.truncate(targets)
            } else if dots || on_album || r.secondary_clicked && !on_artist {
                self.popup(ui.ctx, Menu::track(t.clone(), source))
            } else if r.clicked() && !carried {
                let mods = ui.ctx.input.modifiers;
                if choosing {
                    if pickable {
                        self.click_track_row_selection(ui, &list, i, mods.shift);
                    }
                } else if (mods.command || mods.ctrl || mods.shift) && pickable {
                    self.click_track_row_selection(ui, &list, i, mods.shift);
                    ui.ctx.request_repaint();
                } else if self.track_blocked(t) {
                    ui.ctx.toast(Some(Icon::Warning), tr("This artist is blocked."))
                } else {
                    if let Route::Search(q) = &self.route {
                        let q = q.clone();
                        self.extra.remember(&q);
                        self.remember_history(recent_item_from_track(t));
                    }
                    let ordered: Vec<Track>;
                    let play_ts: &[Track] = if let Some(o) = list.order {
                        ordered = o.iter().filter_map(|&j| ts.get(j).cloned()).collect();
                        &ordered
                    } else {
                        ts
                    };
                    self.play_index(list.name, list.uri, play_ts, i, ui.ctx.time)
                }
            }
        }
        ui.opacity = full;
        (ui.enabled, ui.layer) = (enabled, layer);
        // In the middle between two rows, and that is a little above the next one where they are apart.
        let gap = if mix { mixer::GAP * 0.5 } else if flat { 0. } else { 1. };
        self.row_line(ui, area, slot, |i| area.top() + step * i as f32 - gap)
    }
    pub fn files(&mut self, ui: &mut Ui, ts: &[Track]) {
        ui.spacing = 0.;
        // The Music version begins with the downloads.
        let order = if css::apple() { [1, 0] } else { [0, 1] };
        let names = [tr("Local files"), tr("Downloads")];
        let tab = self.v.files_tab.min(1) as usize;
        page_title(ui, names[tab]);
        ui.space(6.);
        let labels = order.map(|n: usize| names[n]);
        let mut current = order.iter().position(|n| *n == tab).unwrap_or(0);
        if ui.add(Segmented::new(&mut current, &labels).width(ui.available_width().min(280.))).changed() {
            self.v.files_tab = order[current.min(1)] as u8;
        }
        ui.space(14.);
        if self.v.files_tab == 1 {
            self.downloads_page(ui);
            return;
        }
        let folders = self.prefs.local_folders.clone();
        if folders.is_empty() && self.prefs.local_files.is_empty() && ts.is_empty() {
            if state(ui, Icon::Folder, tr("No music folders yet"), tr("Add one or drop it here: MP3, M4A, AAC, FLAC, Ogg, WAV"), Some((tr("Add folder"), Icon::Plus))) && self.can_pick(ui.ctx) {
                self.jobs.pick_folder()
            }
            return;
        }
        ui.space(12.);
        for (i, path) in folders.iter().enumerate() {
            let a = row(ui, 36.);
            let (_, h) = hit(ui, ("folder", i), a, path);
            ui.painter().fill(a, 10., Color::white(0.05 * h));
            ui.painter().icon(vec2(a.left() + 14., a.center().y), 17., Icon::Folder, muted_color());
            text(ui, sub(a, 34., 0., a.width() - 76., 36.), path, 14., Weight::Regular, muted_color().lerp(WHITE, h));
            if !self.v.scanning && icon(ui, ("remove", i), sub(a, a.width() - 34., 1., 34., 34.), Icon::Close, tr("Remove folder"), false) {
                self.forget(vec![path.clone()])
            }
        }
        let files = self.prefs.local_files.len();
        if files > 0 {
            let a = row(ui, 36.);
            let label = tf("Separate files: {count}", &[("count", &files.to_string())]);
            ui.painter().icon(vec2(a.left() + 14., a.center().y), 17., Icon::Music, muted_color());
            text(ui, sub(a, 34., 0., a.width() - 76., 36.), &label, 14., Weight::Regular, muted_color());
            if !self.v.scanning && icon(ui, "remove-files", sub(a, a.width() - 34., 1., 34., 34.), Icon::Close, tr("Remove these files from the list"), false) {
                self.forget(self.prefs.local_files.clone())
            }
        }
        ui.space(8.);
        let a = row(ui, 36.);
        let add = button_width(ui, tr("Add folder"), 14., 51., 126.);
        let label = if self.v.scanning { tr("Scanning…") } else { tr("Rescan") };
        let rescan = button_width(ui, label, 14., 51., 118.);
        // The filter needs its 120 points more than this button its words.
        let words = a.width() >= add + rescan + 144.;
        let rescan = if words { rescan } else { 36. };
        if pill(ui, "add", sub(a, 0., 0., add, 36.), tr("Add folder"), Some(Icon::Plus), false) && self.can_pick(ui.ctx) {
            self.jobs.pick_folder()
        }
        let b = sub(a, add + 8., 0., rescan, 36.);
        if if words { pill(ui, "rescan", b, label, Some(Icon::Repeat), false) } else { icon(ui, "rescan", b, Icon::Repeat, label, false) } {
            self.scan()
        }
        let w = (a.width() - add - rescan - 24.).clamp(120., 320.);
        let field = ui.in_rect("local-filter", sub(a, a.width() - w, 0., w, 36.), |ui| ui.add(TextEdit::new(&mut self.v.local_filter).search().hint(tr("Filter")).width(w)));
        self.v.editing |= field.focused;
        if std::mem::take(&mut self.v.local_focus) {
            ui.ctx.set_focus(Some(field.id))
        }
        ui.space(12.);
        let q = self.v.local_filter.trim().to_lowercase();
        let filter: Vec<Track> = if q.is_empty() {
            vec![]
        } else {
            ts.iter().filter(|t| t.title.to_lowercase().contains(&q) || t.artist_names.to_lowercase().contains(&q)).cloned().collect()
        };
        let songs = if q.is_empty() { ts } else { &filter };
        if songs.is_empty() {
            let (title, hint) = if q.is_empty() {
                (tr("No songs in these folders"), tr("Add another one, or rescan after copying music here"))
            } else {
                (tr("No songs match the filter"), tr("Try part of a title or an artist"))
            };
            state(ui, Icon::Music, title, hint, None);
        } else {
            self.rows(ui, Rows { name: tr("Local files"), uri: LOCAL, tracks: songs, order: None, own: None, limit: usize::MAX, art: ui.available_width() >= pages::TIGHT })
        }
    }
    fn downloads_page(&mut self, ui: &mut Ui) {
        ui.spacing = 0.;
        let songs = self.downloads.track_count();
        let lists = self.downloads.playlists.len();
        let mut playlists: Vec<OfflinePlaylist> = self.downloads.playlists.values().cloned().collect();
        playlists.sort_by_cached_key(|p| p.title.to_lowercase());
        let mut tracks = self.downloads.standalone_tracks();
        for t in &mut tracks {
            if t.title == t.uri {
                if let Some(found) = self.pages.values().find_map(|p| match &**p {
                    Page::List(l) => l.tracks.iter().find(|x| x.uri == t.uri).cloned(),
                    Page::Album(a) => a.tracks.iter().find(|x| x.uri == t.uri).cloned(),
                    Page::Files(ts) => ts.iter().find(|x| x.uri == t.uri).cloned(),
                    Page::Show(_, ts) => ts.iter().find(|x| x.uri == t.uri).cloned(),
                    Page::Track(x) if x.uri == t.uri => Some(x.clone()),
                    _ => None,
                }) {
                    *t = found;
                } else if let Some(now) = self.audio.now_playing.as_ref().filter(|x| x.uri == t.uri) {
                    *t = now.clone();
                }
            }
        }
        if lists == 0 && songs == 0 {
            state(ui, Icon::Download, tr("No downloaded music yet"), tr("Download tracks, playlists or albums to listen offline"), None);
            return;
        }
        let a = row(ui, 72.);
        let gap = 10.;
        let w = ((a.width() - gap) * 0.5).max(100.);
        for (n, (count, label, icon)) in [
            (songs, tr("Downloaded songs"), Icon::Download),
            (lists, tr("Downloaded playlists"), Icon::MusicQueue),
        ]
        .into_iter()
        .enumerate()
        {
            let c = sub(a, n as f32 * (w + gap), 0., w, 72.);
            ui.painter().fill(c, 14., Color::white(0.055));
            ui.painter().icon(vec2(c.left() + 24., c.center().y), 22., icon, accent_color());
            text(ui, sub(c, 46., 13., c.width() - 56., 26.), &count.to_string(), 24., Weight::Bold, WHITE);
            text(ui, sub(c, 46., 40., c.width() - 56., 18.), label, 12.5, Weight::Regular, MUTED);
        }
        ui.space(18.);
        if !playlists.is_empty() {
            section_title(ui, tr("Playlists and albums"));
            ui.space(8.);
            for (n, p) in playlists.iter().enumerate() {
                let b = row(ui, 56.);
                let (r, h) = hit(ui, ("dl-list", n, &p.uri), b, &p.title);
                ui.painter().fill(b, 10., Color::white(0.055 * h));
                let art = Rect::from_center_size(vec2(b.left() + 28., b.center().y), Vec2::splat(42.));
                self.cover(ui, art, &p.art, false, if p.uri == LIKED { Icon::Heart } else { Icon::Music });
                text(ui, sub(b, 60., 8., b.width() - 120., 22.), &p.title, 15., Weight::Medium, WHITE);
                let kind = if p.uri == LIKED {
                    tr("Liked Songs")
                } else if p.kind == OfflineKind::Album {
                    tr("Album")
                } else {
                    tr("Playlist")
                };
                let count = i18n::tn("{count} song", "{count} songs", p.tracks.len() as u64);
                text(ui, sub(b, 60., 29., b.width() - 120., 18.), &format!("{kind} · {count}"), 12.5, Weight::Regular, MUTED);
                let remove = sub(b, b.width() - 42., (b.height() - 34.) * 0.5, 34., 34.);
                if icon(ui, ("dl-remove-list", n, &p.uri), remove, Icon::Trash, tr("Remove download"), false) {
                    self.remove_download(ui.ctx, &p.uri);
                } else if r.clicked() {
                    if let Some(route) = Route::link(&p.uri) {
                        self.go(route)
                    } else {
                        self.open(ui.ctx, &p.uri)
                    }
                }
            }
            ui.space(12.);
        }
        if !tracks.is_empty() {
            section_title(ui, tr("Songs"));
            ui.space(8.);
            self.rows(ui, Rows { name: tr("Downloads"), uri: "rustify:downloads", tracks: &tracks, order: None, own: None, limit: usize::MAX, art: ui.available_width() >= pages::TIGHT });
        }
    }
    /// Takes the songs in `gone` from the list, except for what another entry still covers. The
    /// entries themselves go once that is saved, so a failed attempt can be repeated.
    fn forget(&mut self, gone: Vec<String>) {
        let jobs = self.jobs.clone();
        self.v.scanning = true;
        let keep: Vec<_> = self.prefs.local_folders.iter().chain(&self.prefs.local_files).filter(|p| !gone.contains(p)).cloned().collect();
        tokio::task::spawn_blocking(move || {
            let done = local_files::change_registry(|files| {
                let any = |list: &[String], f: &local_files::LocalFile| list.iter().any(|p| local_files::within(&f.path, p.as_ref()));
                files.retain(|f| !any(&gone, f) || any(&keep, f));
                Ok(())
            });
            jobs.send(match done {
                Ok(()) => Event::Forgotten(gone),
                Err(_) => Event::Scanned(false),
            })
        });
    }
    pub fn settings(&mut self, ui: &mut Ui) {
        page_title(ui, tr("Settings"));
        let search = row(ui, 44.);
        let r = ui.in_rect("settings-search", sub(search, 0., 2., search.width(), 38.), |ui| {
            let a = ui.available();
            ui.add(TextEdit::new(&mut self.v.settings_query).search().hint(tr("Search settings")).width(a.width()))
        });
        ui.ctx.access_label(r.id, tr("Search settings"));
        self.v.editing |= r.focused;
        let q = self.v.settings_query.trim().to_lowercase();
        let searching = !q.is_empty();
        if searching {
            SETTINGS_FOUND.set(0);
        }
        let note = |ui: &mut Ui, s: &str| setting_note(ui, s, searching);
        ui.space(4.);
        if let Some(b) = self.setting(ui, tr("Language")) {
            let current = self.extra.language.unwrap_or_else(i18n::current);
            let mut selected = current.index();
            let names: Vec<&str> = Language::ALL.iter().map(|l| l.native_name()).collect();
            let picked = ui.in_rect("language", b, |ui| {
                ComboBox::new(&mut selected, &names)
                    .width(b.width())
                    .max_height(220.)
                    .show(ui)
            });
            if picked {
                let next = Language::from_index(selected);
                if next != current {
                    self.extra.language = Some(next);
                    i18n::set(next);
                    self.v.lang_at = ui.ctx.time.max(0.001);
                    self.save();
                    crate::tray::refresh_language();
                    // Spotify's own titles are in the old language.
                    self.pages.retain(|r, _| matches!(r, Route::Profile | Route::Library(_)));
                    self.loading.clear();
                    self.errors.clear();
                    self.reload(Route::library());
                    ui.ctx.request_repaint();
                }
            }
        }
        if !searching {
            ui.space(8.);
            let a = row(ui, 94.);
            surface(ui, a, 23., 0.);
            let exit = button_width(ui, tr("Sign out"), 14., 32., 118.);
            if let Some(p) = self.pages.get(&Route::Profile).cloned() {
                if let Page::Profile(user) = p.as_ref() {
                    self.cover(
                        ui,
                        sub(a, 15., 14., 66., 66.),
                        &user.avatar,
                        true,
                        Icon::User,
                    );
                    text(
                        ui,
                        sub(a, 98., 14., a.width() - exit - 137., 36.),
                        &user.display_name,
                        22.,
                        Weight::Bold,
                        WHITE,
                    );
                    let status = if self.v.plan.is_empty() {
                        tr("Signed in with Spotify").into()
                    } else {
                        format!("Spotify {}, {}", self.v.plan, self.v.market)
                    };
                    text(
                        ui,
                        sub(a, 98., 49., a.width() - exit - 137., 25.),
                        &status,
                        14.,
                        Weight::Regular,
                        MUTED,
                    )
                }
            } else {
                text(
                    ui,
                    a.shrink(18.),
                    tr("Spotify account"),
                    19.,
                    Weight::Semibold,
                    WHITE,
                )
            }
            if pill(
                ui,
                "exit",
                sub(a, a.width() - 19. - exit, 28., exit, 38.),
                tr("Sign out"),
                None,
                false,
            ) {
                self.popup(ui.ctx, Menu::Logout)
            }
        }
        if !searching { group(ui, tr("Playback")); }
        if let Some(a) = self.setting(ui, tr("Volume")) {
            self.volume(ui, a);
        }
        if let Some(b) = self.setting(ui, tr("Audio output")) {
            if pill(ui, "output", b, tr("Choose device"), Some(Icon::Devices), false) {
                self.v.pane = Pane::AudioOutput;
                self.jobs.outputs()
            }
        }
        // It is below the outputs, but found from here too.
        let alone = self.extra.is_exclusive();
        if searching && exclusive::offered() && self.setting_switch(ui, tr("Exclusive mode"), alone) {
            self.set_exclusive(!alone)
        }
        self.unplugged_setting(ui);
        self.room_setting(ui);
        self.line_start_setting(ui);
        self.on_beat_setting(ui);
        self.awake_setting(ui);
        let labels: Vec<&str> = AudioQuality::ALL.iter().map(|q| tr(q.label())).collect();
        if let Some(b) = self.setting(ui, tr("Streaming quality")) {
            let mut quality = self.extra.audio_quality.index();
            let picked = ui.in_rect("streaming-quality", b, |ui| {
                ComboBox::new(&mut quality, &labels)
                    .width(b.width())
                    .max_height(260.)
                    .show(ui)
            });
            if picked {
                let next = AudioQuality::from_index(quality);
                if next != self.extra.audio_quality {
                    self.extra.audio_quality = next;
                    rustify_core::spclient::set_audio_quality(next);
                    self.save();
                    if self.remote_target().is_none() && self.audio.now_playing.is_some() {
                        self.player.reload_audio();
                    }
                }
            }
        }
        note(ui, tr(self.extra.audio_quality.detail()));
        if !searching {
            let format = &self.audio.format_label;
            let target = playback::stream_name(format)
                .filter(|_| self.audio.now_playing.is_some())
                .map(|name| (name.to_owned(), playback::stream_badge(format)));
            if self.v.stream_note != target {
                self.v.stream_note_prev = self.v.stream_note.take();
                self.v.stream_note = target;
                self.v.stream_note_at = ui.ctx.time.max(0.001);
            }
            let t = if self.extra.reduce || self.v.stream_note_at <= 0. {
                1.
            } else {
                ((ui.ctx.time - self.v.stream_note_at) / 0.18).clamp(0., 1.) as f32
            };
            if t < 1. {
                ui.ctx.request_repaint()
            }
            let ease = t * t * (3. - 2. * t);
            // Both notes share one slot, so nothing below them moves when the line changes.
            let fallback = tr("Auto picks the best quality available. Lossless prefers FLAC and falls back to 320 kbps; requires Spotify Premium.");
            let fallback_layout = ui.layout_text(fallback, &TextStyle::new(14.).wrap(ui.available_width()));
            let a = row(ui, fallback_layout.size.y.max(28.));
            let left = if self.v.stream_note.is_some() { self.signal_button(ui, a) } else { a };
            let draw_note = |ui: &mut Ui, note: &Option<(String, Option<&'static str>)>, alpha: f32| {
                if alpha <= 0.002 {
                    return;
                }
                match note {
                    None => {
                        let y = (a.center().y - fallback_layout.size.y * 0.5).round();
                        ui.painter().text(vec2(a.left().round(), y), &fallback_layout, muted_color().fade(alpha));
                    }
                    Some((name, badge)) => {
                        let line = tf("Currently playing: {format}", &[("format", name)]);
                        let badge = badge.map(|badge| ui.layout_text(badge, &TextStyle::new(11.5).weight(Weight::Semibold)));
                        // The badge is short and says it too, so the words give way.
                        let room = left.width() - badge.as_ref().map_or(0., |bl| bl.size.x + 32.);
                        let style = snug(ui, &line, TextStyle::new(14.), room);
                        let short = fitted(ui, &line, &style, room);
                        let l = ui.layout_text(short.as_ref().map_or(&line, |s| s), &style);
                        let y = (a.center().y - l.size.y * 0.5).round();
                        ui.painter().text(vec2(a.left().round(), y), &l, muted_color().fade(alpha));
                        if let Some(bl) = badge {
                            let b = rect(a.left() + l.size.x + 10., a.center().y - 11., bl.size.x + 22., 22.);
                            ui.painter().fill(b, Corner::Capsule, Color::hex(0x3b82f6).fade(alpha));
                            let ink = if css::apple() { always_white(ui.ctx) } else { WHITE };
                            ui.painter().text(
                                vec2((b.center().x - bl.size.x * 0.5).round(), (b.center().y - bl.size.y * 0.5).round()),
                                &bl,
                                ink.fade(alpha),
                            );
                        }
                    }
                }
            };
            if self.v.stream_note_at > 0. && t < 1. {
                draw_note(ui, &self.v.stream_note_prev, 1. - ease);
            }
            draw_note(ui, &self.v.stream_note, if self.v.stream_note_at > 0. { ease } else { 1. });
        }
        self.level_setting(ui);
        self.quiet_setting(ui);
        self.transpose_settings(ui);
        let enabled = ui.enabled;
        if self.audio.context_uri == rustify_core::dj::URI {
            note(ui, tr("DJ controls the order of this set. Your playback settings return when you play something else."));
            ui.enabled = false;
        }
        let mut mode = match self.audio.repeat {
            RepeatMode::Off => 0,
            RepeatMode::Context => 1,
            RepeatMode::Track => 2,
        };
        if let Some(b) = self.setting(ui, tr("Repeat")) {
            let repeat_labels = [tr("Off"), tr("All"), tr("One")];
            if ui
                .in_rect("rep", b, |ui| {
                    ui.add(Segmented::new(&mut mode, &repeat_labels).width(b.width()))
                })
                .changed()
            {
                self.set_repeat_active(
                    [RepeatMode::Off, RepeatMode::Context, RepeatMode::Track][mode],
                )
            }
        }
        if self.setting_switch(ui, tr("Shuffle"), self.audio.shuffle) {
            self.flip_shuffle()
        }
        self.fresh_settings(ui);
        self.skip_settings(ui);
        self.ai_settings(ui);
        if self.setting_switch(ui, tr("Auto-advance"), self.audio.auto_advance) {
            self.player.set_auto_advance(!self.audio.auto_advance)
        }
        ui.enabled = enabled;
        if self.setting_switch(ui, tr("Remember my place in lists"), !self.extra.no_places) {
            self.extra.no_places ^= true;
            self.save()
        }
        note(ui, tr("Playlists and albums offer to go on with the song you left them at."));
        self.taste_settings(ui);
        if self.setting_switch(ui, tr("Media keys"), !self.extra.no_keys) {
            self.extra.no_keys ^= true;
            self.save()
        }
        if !self.extra.no_keys {
            note(
                ui,
                if self.media.is_some() && !self.v.media_error {
                    tr("Media session ready")
                } else {
                    tr("Media session unavailable. Toggle to retry.")
                },
            )
        }
        if self.setting_switch(ui, tr("Spotify Connect (beta)"), !self.extra.no_connect) {
            self.sync_devices(self.extra.no_connect)
        }
        if !self.extra.no_connect {
            note(ui, tr(&self.connect.status()));
            if self.extra.private_session() {
                note(
                    ui,
                    tr("Connect uses a private Spotify session, so Discord shows only Rustify."),
                );
            }
        } else {
            note(ui, tr("Rustify plays on its own"))
        }
        if self.setting_switch(ui, tr("Jam (beta)"), self.extra.jam) {
            self.use_jam(!self.extra.jam)
        }
        note(ui, tr("Listen together and share one queue. Beginning one needs Premium. Spotify can change this at any time, and then it stops working."));
        if !searching { group(ui, tr("Downloads")); }
        if let Some(b) = self.setting(ui, tr("Download quality")) {
            let mut quality = self.extra.download_quality.index();
            let picked = ui.in_rect("download-quality", b, |ui| {
                ComboBox::new(&mut quality, &labels)
                    .width(b.width())
                    .max_height(260.)
                    .show(ui)
            });
            if picked {
                self.extra.download_quality = AudioQuality::from_index(quality);
                self.save();
            }
        }
        note(ui, tr(self.extra.download_quality.detail()));
        if let Some(a) = self.setting(ui, tr("Download folder")) {
            if pill(ui, "download-folder", a, tr("Change…"), Some(Icon::Folder), false) {
                self.pick_download_folder(ui.ctx, None);
            }
        }
        if !searching {
            let folder = self.download_dir().display().to_string();
            let a = row(ui, 24.);
            let l = clamp(ui, &folder, 12.5, Weight::Regular, a.width(), 1);
            ui.painter().text(vec2(a.left(), a.center().y - l.size.y * 0.5), &l, MUTED);
            if let Some(exp) = self.v.export.as_ref() {
                let (done, total, current, canceling) =
                    (exp.done, exp.total, exp.current.clone(), exp.canceling);
                let label = if canceling {
                    tr("Canceling…").to_string()
                } else if total > 0 {
                    tf(
                        "Downloading {done} of {total}",
                        &[("done", &done.to_string()), ("total", &total.to_string())],
                    )
                } else {
                    tr("Downloading…").to_string()
                };
                let a = row(ui, 32.);
                text(ui, sub(a, 0., 0., a.width() - 92., 32.), &label, 13., Weight::Medium, WHITE);
                if outline(ui, "cancel-export", sub(a, a.width() - 84., 0., 84., 30.), tr("Cancel")) {
                    self.cancel_export(ui.ctx);
                }
                if !current.is_empty() {
                    let a = row(ui, 20.);
                    let l = clamp(ui, &current, 12., Weight::Regular, a.width(), 1);
                    ui.painter().text(vec2(a.left(), a.center().y - l.size.y * 0.5), &l, MUTED);
                }
                ui.ctx.request_repaint_after(Duration::from_millis(33));
            }
        }
        if !searching || settings_hit_any(&q, &["Equalizer", "Bass", "Treble", "Preset", "EQ", "Crossfeed", "Balance", "Headphones", "Headphone correction"]) {
            if searching {
                settings_mark();
            }
            self.equalizer(ui);
        }
        if !searching { group(ui, tr("Appearance")); }
        if settings_hit_any(&q, &["Appearance", "Themes", "skin", "Spotify", "Liquid Glass", "interface", "Color themes"]) {
            if searching {
                settings_mark();
            }
            let size = control_width(ui);
            let b = setting_row(ui, tr("Version of the interface and themes"), size);
            if pill(ui, "themes", b, tr("Themes"), Some(Icon::Palette), false) {
                self.visit(Route::Themes)
            }
        }
        if icons::TO_CHOOSE && (!searching || settings_hit_any(&q, &["App icon", "icon", "logo", "Glass", "Dark", "Graphite", "Silver", "Midnight", "Classic"])) {
            if searching {
                settings_mark();
            }
            self.app_icon(ui)
        }
        if css::apple() && (!searching || settings_hit_any(&q, &["Light or dark", "Light", "Dark", "theme"])) {
            if searching {
                settings_mark();
            }
            self.light_or_dark(ui)
        }
        if css::apple() {
            self.glass_settings(ui)
        }
        if css::apple() && (!searching || settings_hit_any(&q, &["Bring back the Spotify player", "Spotify", "player", "panel", "lyrics"])) {
            if searching {
                settings_mark();
            }
            self.spotify_player(ui)
        }
        if !css::spotify() && !css::apple() {
            self.glass_settings(ui)
        }
        // These two are on the page with the themes.
        if searching {
            self.theme_backdrop(ui);
            self.color_settings(ui, &q);
            self.own_style(ui, &q)
        }
        if !searching || settings_hit_any(&q, &["Zoom level", "zoom", "scale"]) {
            if searching {
                settings_mark();
            }
            self.zoom_level(ui);
        }
        if !css::spotify() && !css::apple() && self.setting_switch(ui, tr("Blurred artwork"), !self.extra.plain) {
            self.extra.plain ^= true;
            self.save()
        }
        let labels = ArtworkQuality::ALL.map(|q| tr(q.label()));
        if let Some(b) = self.setting_of(ui, tr("Artwork quality"), &labels) {
            let mut quality = self.extra.artwork as usize;
            if ui.in_rect("artwork-quality", b, |ui| ui.add(Segmented::new(&mut quality, &labels).width(b.width()))).changed() {
                self.set_artwork(ui.ctx, ArtworkQuality::ALL[quality])
            }
        }
        note(
            ui,
            match self.extra.artwork {
                ArtworkQuality::Low => tr("Loads the smallest covers. Saves traffic and memory, but looks soft."),
                ArtworkQuality::Default => tr("Loads covers as large as they are shown."),
                ArtworkQuality::Highest => tr("Loads the original of large covers, up to 700 KB each."),
            },
        );
        self.wave_settings(ui);
        self.worn_settings(ui);
        self.past_settings(ui);
        if self.setting_switch(ui, tr("Recommended songs below my playlists"), !self.extra.no_suggestions) {
            self.extra.no_suggestions ^= true;
            self.save()
        }
        if self.setting_switch(ui, tr("Canvas in Now Playing"), self.extra.canvas) {
            self.extra.canvas ^= true;
            self.save()
        }
        let fps_labels = [tr("60 fps"), tr("90 fps"), tr("Adaptive")];
        if let Some(b) = self.setting_of(ui, tr("Frame rate limit"), &fps_labels) {
            let mut limit = match self.extra.fps_limit {
                FpsLimit::Fps60 => 0,
                FpsLimit::Fps90 => 1,
                FpsLimit::Adaptive => 2,
            };
            if ui
                .in_rect("fps-limit", b, |ui| {
                    ui.add(Segmented::new(&mut limit, &fps_labels).width(b.width()))
                })
                .changed()
            {
                self.extra.fps_limit = match limit {
                    0 => FpsLimit::Fps60,
                    1 => FpsLimit::Fps90,
                    _ => FpsLimit::Adaptive,
                };
                self.save();
            }
        }
        note(ui, tr("Adaptive follows the display refresh rate."));
        if self.setting_switch(ui, tr("Automatic performance"), !self.extra.no_tune) {
            self.extra.no_tune ^= true;
            self.pace = Default::default();
            self.save()
        }
        note(ui, tr("Measures how busy motion keeps the graphics card and the processor, and leaves out what you can’t see: first frames above 60 per second, then the finest light in the glass."));
        if self.setting_switch(ui, tr("Energy saver, 30 fps"), self.extra.eco) {
            self.extra.eco ^= true;
            self.save()
        }
        let much = [tr("Off"), tr("Small|motion"), tr("Lively")];
        if let Some(b) = self.setting_of(ui, tr("Move with the music"), &much) {
            let mut n = beat::Beat::ALL.iter().position(|b| *b == self.extra.beat).unwrap_or(1);
            if ui.in_rect("beat", b, |ui| ui.add(Segmented::new(&mut n, &much).width(b.width()))).changed() {
                self.extra.beat = beat::Beat::ALL[n];
                self.save()
            }
        }
        note(ui, tr("The small bars beside the song that plays show its real sound. Lively adds a light around the play button and the cover, once in every bar."));
        if self.setting_switch(ui, tr("Reduce motion"), self.extra.reduce) {
            self.extra.reduce ^= true;
            self.save()
        }
        if self.setting_switch(ui, tr("Library as covers only"), self.extra.compact) {
            let next = !self.extra.compact;
            self.fold_library(next)
        }
        #[cfg(windows)]
        {
            if !searching { group(ui, tr("Startup and window behavior")); }
            self.startup_setting(ui);
        }
        #[cfg(not(windows))]
        if !searching { group(ui, tr("Window")); }
        let minimize = self.extra.close_behavior == CloseBehavior::MinimizeToTray;
        if self.setting_switch(ui, tr("Close button should minimize the Rustify window"), minimize) {
            self.extra.close_behavior = if minimize { CloseBehavior::Quit } else { CloseBehavior::MinimizeToTray };
            self.save();
        }
        note(
            ui,
            match (tray::enabled(), minimize) {
                (false, _) => tr("This desktop has no tray, so closing the window quits Rustify."),
                (true, true) => tr("Rustify keeps playing and waits in the tray."),
                (true, false) => tr("Closing the window quits Rustify."),
            },
        );
        if tray::NOTES && self.setting_switch(ui, tr("Notify when the song changes"), self.extra.song_notes) {
            self.extra.song_notes ^= true;
            self.save()
        }
        if tray::NOTES {
            note(ui, tr("With the cover, and only while another window is in front."));
        }
        self.next_settings(ui);
        if !searching { group(ui, tr("Lyrics")); }
        let lyric_sizes = [tr("Small"), tr("Normal|size"), tr("Large")];
        if let Some(b) = self.setting_of(ui, tr("Text size"), &lyric_sizes) {
            if ui
                .in_rect("text-size", b, |ui| {
                    ui.add(
                        Segmented::new(&mut self.extra.lyric_size, &lyric_sizes)
                            .width(b.width()),
                    )
                })
                .changed()
            {
                self.save()
            }
        }
        let modes = LyricMode::ALL.map(|(_, label)| tr(label));
        if let Some(b) = self.setting_of(ui, tr("Highlight"), &modes) {
            let mut mode = self.extra.lyric_mode as usize;
            if ui.in_rect("lyric-mode", b, |ui| ui.add(Segmented::new(&mut mode, &modes).width(b.width()))).changed() {
                self.extra.lyric_mode = LyricMode::ALL[mode].0;
                self.save()
            }
        }
        if self.setting_switch(ui, tr("Furigana above kanji"), !self.extra.no_furigana) {
            self.extra.no_furigana ^= true;
            self.save()
        }
        if self.setting_switch(ui, tr("Japanese, Korean and Chinese in Latin letters"), self.extra.lyric_latin) {
            self.extra.lyric_latin ^= true;
            self.save()
        }
        self.translation_settings(ui);
        if let Some(b) = self.setting(ui, tr("Timing adjustment")) {
            if icon(
                ui,
                "earlier",
                sub(b, 0., 0., 34., 34.),
                Icon::Minus,
                tr("Delay by 100 ms"),
                false,
            ) {
                self.extra.offset = (self.extra.offset - 100).max(-5000);
                self.save()
            }
            if icon(
                ui,
                "later",
                sub(b, b.width() - 34., 0., 34., 34.),
                Icon::Plus,
                tr("Advance by 100 ms"),
                false,
            ) {
                self.extra.offset = (self.extra.offset + 100).min(5000);
                self.save()
            }
            if pill(
                ui,
                "offset-reset",
                b.shrink2(vec2(42., 0.)),
                &format!("{:+} ms", self.extra.offset),
                None,
                false,
            ) {
                self.extra.offset = 0;
                self.save()
            }
        }
        self.overlay_settings(ui);
        if !searching { group(ui, tr("Scrobbling")); }
        self.scrobble_settings(ui, &q);
        if !searching { group(ui, tr("Discord Rich Presence")); }
        if self.setting_switch(ui, tr("Share listening activity"), self.extra.discord) {
            self.extra.discord ^= true;
            self.discord_changed();
        }
        if self.extra.discord {
            if let Some(b) = self.setting(ui, tr("Show in Discord as")) {
                let mut source = self.extra.discord_source as usize;
                if ui.in_rect("discord-source", b, |ui| ui.add(Segmented::new(&mut source, &["Rustify", "Spotify"]).width(b.width()))).changed() {
                    self.extra.discord_source = [DiscordSource::Rustify, DiscordSource::Spotify][source];
                    self.discord_changed();
                }
            }
        }
        note(
            ui,
            if self.extra.own_presence() {
                match &self.presence {
                    Some(_) if self.v.last_presence.is_none() => tr("Ready to share when you play music."),
                    Some(p) if p.connected() => tr("Discord accepted your listening activity."),
                    _ => tr("Waiting for the Discord desktop app."),
                }
            } else if !self.extra.discord {
                tr("Sharing is off.")
            } else if self.extra.no_connect {
                tr("Turn on Spotify Connect (beta) so that Discord can see what you play.")
            } else {
                tr("Discord shows your usual Spotify activity. Link Spotify in Discord under Connections and turn on showing it as your status there.")
            },
        );
        if self.extra.own_presence() {
            note(
                ui,
                tr("Uses the Rustify Discord application. The GitHub button is visible to other viewers; Discord hides it from your own profile."),
            );
        }
        if !searching { group(ui, tr("Storage")); }
        if let Some(a) = self.setting(ui, tr("Cache limit after restart")) {
            let limits = [128, 256, 512, 1024, 2048];
            let mut i = limits
                .iter()
                .position(|v| *v == self.prefs.audio_cache_limit_mb)
                .unwrap_or(2);
            if ui
                .in_rect("limit", a, |ui| {
                    ui.add(Segmented::new(&mut i, &["128", "256", "512", "1G", "2G"]).width(a.width()))
                })
                .changed()
            {
                self.prefs.audio_cache_limit_mb = limits[i];
                self.save()
            }
        }
        if !searching || settings_hit_any(&q, &["Clear cache", "cache", "storage"]) {
            if searching {
                settings_mark();
            }
            ui.horizontal(|ui| {
                let size = (self.v.cache_bytes.unwrap_or(0) / 1048576).to_string();
                if action(
                    ui,
                    &tf("Clear cache, {size} MB", &[("size", &size)]),
                    Icon::Trash,
                    false,
                ) {
                    self.popup(ui.ctx, Menu::Clear)
                }
            });
        }
        if !searching { group(ui, tr("Proxy")); }
        if !searching || settings_hit_any(&q, &["Proxy type", "proxy", "Apply and reconnect"]) {
            if searching {
                settings_mark();
            }
            let size = control_width(ui);
            let a = setting_row(ui, tr("Proxy type"), size);
            self.v.proxy.mode(ui, a);
            self.v.proxy.fields(ui);
            self.v.editing |= self.v.proxy.typing;
            if self.v.proxy.ready() && action(ui, tr("Apply and reconnect"), Icon::Check, true) {
                self.v.reconnect = self.v.proxy.apply(ui.ctx)
            }
        }
        if !searching { group(ui, tr("Keyboard")); }
        self.shortcut_settings(ui, &q);
        if !searching { group(ui, tr("Other programs")); }
        self.control_settings(ui, &q);
        if !searching { group(ui, tr(tables::GROUP)); }
        self.table_settings(ui, &q);
        if !searching { group(ui, tr("Move to another computer")); }
        self.backup_settings(ui, &q);
        if !searching { group(ui, tr("About Rustify")); }
        if !searching || settings_hit_any(&q, &["About Rustify", "debug", "update", "license", "version", "bug"]) {
            if searching {
                settings_mark();
            }
            let about = tf(
                "Rustify {version} is independent of Spotify AB.",
                &[("version", updater::CURRENT_VERSION)],
            );
            note(ui, &about);
            note(ui, tr("PlayPlay resources by SpotiRip-Lossless, CC BY-NC-SA 4.0."));
            let u = row(ui, 42.);
            // Both buttons below each other have one width.
            let [copy, check] = [tr("Copy debug info"), tr("Check for updates")];
            let wide = button_width(ui, copy, 14., 56., 176.).max(button_width(ui, check, 14., 56., 176.)).min(u.width() * 0.6);
            text(ui, sub(u, 0., 0., u.width() - wide - 24., 42.), &debug_info::build(), 14., Weight::Medium, MUTED);
            if pill(ui, "copy-debug-info", sub(u, u.width() - wide, 2., wide, 38.), copy, Some(Icon::Copy), false) {
                self.v.copy_debug_info = true
            }
            note(ui, tr("For bug reports: this build, your system and how playback does. No account, file or song names."));
            if user_data::OWN_NAME.is_none() {
                let u = row(ui, 42.);
                let checking = self.updater.checking();
                let spinning = checking && !self.extra.reduce;
                if spinning {
                    sized_spinner(ui, u.min + vec2(10., 21.), 0.9, 8.);
                }
                let x = if spinning { 26. } else { 0. };
                text(
                    ui,
                    sub(u, x, 0., u.width() - wide - 4. - x, 42.),
                    &self.updater.summary(),
                    14.,
                    Weight::Medium,
                    MUTED,
                );
                if pill(
                    ui,
                    "check-update",
                    sub(u, u.width() - wide, 2., wide, 38.),
                    check,
                    Some(Icon::Download),
                    false,
                ) && !checking
                {
                    self.updater.check_now();
                }
            }
            #[cfg(windows)]
            crate::setup::portable_action(ui, &mut self.setup_child);
            ui.hyperlink(
                tr("View license"),
                "https://creativecommons.org/licenses/by-nc-sa/4.0/",
            );
        }
        if searching && SETTINGS_FOUND.get() == 0 {
            let a = row(ui, 132.);
            ui.painter().icon(vec2(a.center().x, a.top() + 30.), 26., Icon::Search, muted_color());
            center(ui, sub(a, 0., 58., a.width(), 26.), tr("No settings found"), 17., Weight::Semibold, WHITE);
            center(ui, sub(a, 0., 86., a.width(), 22.), tr("Try another word or phrase"), 13., Weight::Regular, MUTED);
        }
    }
    /// The interface size: a line of stops, and above three of them how much fits a page then.
    fn zoom_level(&mut self, ui: &mut Ui) {
        let now = self.extra.zoom.clamp(-ZOOM_STEPS, ZOOM_STEPS);
        let w = ui.available_width();
        let [larger, smaller, usual] = [shortcuts::Action::Larger, shortcuts::Action::Smaller, shortcuts::Action::UsualSize].map(|a| self.extra.shortcuts.caps(a).join(" "));
        let keys = [("larger", larger.as_str()), ("smaller", &smaller), ("usual", &usual)];
        let hint = if keys.iter().all(|k| !k.1.is_empty()) { tf("{larger} and {smaller} change it anywhere, {usual} goes back to 100%.", &keys) } else { String::new() };
        let reset = button_width(ui, tr("Reset"), 14., 32., 78.).min(w * 0.4);
        let hint = ui.layout_text(&hint, &TextStyle::new(13.).wrap(w - reset - 44.));
        let a = row(ui, hint.size.y + 224.);
        ui.painter().fill(a, 13., Color::white(0.044));
        text(ui, sub(a, 15., 12., w - reset - 44., 22.), tr("Zoom level"), 15., Weight::Medium, WHITE);
        ui.painter().text(vec2(a.left() + 15., a.top() + 36.), &hint, MUTED);
        let mut to = None;
        if ui.add_enabled(now != 0, |ui| pill(ui, "zoom-reset", sub(a, w - reset - 14., 12., reset, 34.), tr("Reset"), None, false)) {
            to = Some(0)
        }
        ui.ctx.access_label(ui.make_id("zoom-reset"), tr("Reset zoom level"));
        // Next to a side panel in the smallest window the pictures shrink, so the outer ones stay inside.
        let k = if w < 380. { 0.75 } else { 1. };
        let step = ((w - 30.) / 7.).min((w - 30. - 84. * k) / 6.);
        let x = |n: i8| a.center().x + n as f32 * step;
        let color = |h: f32, t: f32| muted_color().lerp(WHITE, h).lerp(accent_color(), t);
        let top = a.top() + hint.size.y + 56.;
        for (n, raw_name, (cols, lines, tall), covers) in [(-3, "Dense", (3, 3, 4.), 6), (0, "Default", (2, 2, 7.), 4), (3, "Spacious", (2, 2, 13.), 3)] {
            let name = tr(raw_name);
            let b = rect(x(n) - 42. * k, top + 66. * (1. - k), 84. * k, 66. * k).snap(ui.ctx.pixels_per_point);
            let zoom_name = tf("{name} zoom", &[("name", name)]);
            let (r, h, t) = choice(ui, raw_name, sub(b, 0., 0., b.width(), b.height() + 26.), &zoom_name, n == now);
            let c = color(h, t);
            let mut p = ui.painter();
            p.fill(b, 9., Color::black(0.2));
            p.stroke(b, 9., 1., c.fade(0.45 + 0.55 * t));
            let c = c.fade(0.5 + 0.5 * t);
            let mut tile = |x: f32, y: f32, w: f32, h: f32| p.fill(sub(b, x * k, y * k, w * k, h * k), 2. * k, c);
            let wide = 72. / cols as f32;
            for i in 0..cols * lines {
                tile(7. + (i % cols) as f32 * wide, 7. + (i / cols) as f32 * (tall + 2.), wide - 2., tall)
            }
            let (z, y) = (72. / covers as f32, 7. + lines as f32 * (tall + 2.));
            for i in 0..covers * ((61. - y) / z).round() as i32 {
                tile(7. + (i % covers) as f32 * z, y + (i / covers) as f32 * z, z - 2., z - 2.)
            }
            // Up to the edge of the panel, and to the name next to it.
            let side = (w * 0.5 - 3. * step - 4.).clamp(42., (1.5 * step).max(42.));
            let half = if n == 0 { 3. * step - side - 8. } else { side };
            center_snug(ui, rect(x(n) - half, b.bottom() + 4., 2. * half, 22.), name, 13., Weight::Medium, WHITE.lerp(accent_color(), t));
            if r.clicked() {
                to = Some(n)
            }
        }
        for n in -ZOOM_STEPS..=ZOOM_STEPS {
            let name = format!("{:.0}%", zoom(n) * 100.);
            let b = rect(x(n) - step * 0.5, top + 104., step, 50.);
            let (r, h, t) = choice(ui, ("zoom", n), b, &name, n == now);
            // Only its place goes to whole pixels: rounding the size too would make it oval.
            let dot = Rect::from_min_size(rect(x(n) - 8., b.top() + 7., 16., 16.).snap(ui.ctx.pixels_per_point).min, vec2(16., 16.));
            let mut p = ui.painter();
            if n < ZOOM_STEPS {
                p.fill(rect(dot.right() + 4., dot.center().y - 1., step - 24., 2.), 1., Color::white(0.14))
            }
            p.stroke(dot, Corner::Capsule, 1.5, color(h, t));
            p.fill(dot.shrink(8. - 4. * t), Corner::Capsule, accent_color().fade(t));
            ui.focus_ring(r.id, dot, Corner::Capsule);
            center(ui, sub(b, 0., 28., step, 20.), &name, 12.5, Weight::Medium, color(h, t));
            // One Tab stop for all of them: the chosen one.
            if n == now {
                ui.focusable(r.id)
            } else if r.focused {
                ui.ctx.set_focus(Some(ui.make_id(("zoom", now))))
            }
            if r.clicked() {
                to = Some(n)
            } else if r.focused {
                let by = ui.ctx.input.take_key(Key::Right) as i8 - ui.ctx.input.take_key(Key::Left) as i8;
                to = to.or((by != 0).then_some((n + by).clamp(-ZOOM_STEPS, ZOOM_STEPS)))
            }
        }
        if let Some(n) = to.filter(|n| *n != now) {
            self.rescale(ui.ctx, if n == 0 { 0 } else { n - now })
        }
    }
    #[cfg(windows)]
    fn startup_setting(&mut self, ui: &mut Ui) {
        use crate::autostart::Mode;
        let modes = [Mode::Off, Mode::Normal, Mode::Minimized];
        let labels = [tr("No"), tr("Yes"), tr("Minimized")];
        let Some(b) = self.setting_with(ui, tr("Launch Rustify on Windows startup"), 158.) else { return };
        // Refresh external changes without querying the registry every frame.
        let current = match self.startup {
            Some((at, mode)) if at.elapsed() < Duration::from_secs(1) => mode,
            _ => {
                let mode = Mode::current().unwrap_or_default();
                self.startup = Some((Instant::now(), mode));
                mode
            }
        };
        let mut selected = current as usize;
        let picked = ui.in_rect("windows-startup", b, |ui| {
            ComboBox::new(&mut selected, &labels)
                .width(b.width())
                .show(ui)
        });
        let next = modes.get(selected).copied().unwrap_or(current);
        if picked && next != current {
            if next.apply().is_err() {
                ui.ctx.toast(
                    Some(Icon::Warning),
                    tr("Couldn’t change Windows startup settings."),
                );
            }
            self.startup = None;
        }
    }
    pub fn setting(&self, ui: &mut Ui, label: &str) -> Option<Rect> {
        let size = control_width(ui);
        self.setting_with(ui, label, size)
    }
    /// The same for a choice between these `words`, which has room for long ones.
    pub fn setting_of(&self, ui: &mut Ui, label: &str, words: &[&str]) -> Option<Rect> {
        let size = choice_width(ui, words);
        self.setting_with(ui, label, size)
    }
    /// A line with a control of width `size` at its end. A label without enough room wraps. `None`
    /// when the search hides the line: its control must not be there for the keyboard either.
    fn setting_with(&self, ui: &mut Ui, label: &str, size: f32) -> Option<Rect> {
        let query = self.v.settings_query.trim();
        if !query.is_empty() {
            if !settings_hit(query, label) {
                return None;
            }
            settings_mark();
        }
        Some(setting_row(ui, label, size))
    }
    /// The glass. The window itself shows what a change does.
    fn glass_settings(&mut self, ui: &mut Ui) {
        let before = self.extra.glass;
        let mut done = false;
        if let Some(b) = self.setting(ui, tr("Glass")) {
            // Equal ones, unless a word needs more than that.
            let room = b.width() - 8.;
            let words = glass::GlassStyle::PRESETS.map(|(label, _)| ui.ctx.measure(tr(label), 12.5, Weight::Semibold).x + 20.);
            let all: f32 = words.iter().sum();
            let equal = words.iter().all(|w| *w <= room / 3.);
            let mut x = 0.;
            for (n, (label, preset)) in glass::GlassStyle::PRESETS.into_iter().enumerate() {
                let w = if equal { room / 3. } else if all <= room { words[n] + (room - all) / 3. } else { words[n] * room / all };
                // How round the corners are is a matter of its own.
                let preset = glass::GlassStyle { round: before.round, ..preset };
                if chip(ui, label, sub(b, x, 1., w, 32.), tr(label), 12.5, before == preset) {
                    self.extra.glass = preset;
                    done = true
                }
                x += w + 4.
            }
        }
        // Whoever looks for the glass finds all of it.
        let query = self.v.settings_query.trim().to_string();
        let all = !query.is_empty() && settings_hit(&query, tr("Glass"));
        for (label, field, usual) in glass::GlassStyle::SLIDERS {
            // The corners of Music are what they are there.
            if css::apple() && label == "Rounded corners" {
                continue;
            }
            let row = if all { Some(setting_row(ui, tr(label), control_width(ui))) } else { self.setting(ui, tr(label)) };
            let Some(b) = row else { continue };
            let set = *field(&mut self.extra.glass);
            let mut value = set.map_or_else(|| usual(&ui.ctx.theme).round(), f32::from);
            let r = ui.in_rect(label, sub(b, 0., 1., b.width() - 74., 32.), |ui| {
                ui.add(Slider::new(&mut value, 0.0..=100.0).step(1.).scale(0.59).width(ui.available_width()).tint(accent_color()).track_color(Color::white(0.18)))
            });
            ui.ctx.access_label(r.id, tr(label));
            right(ui, sub(b, b.width() - 70., 0., 40., 34.), &format!("{value:.0}%"), 13., Weight::Medium, MUTED);
            if r.changed() {
                *field(&mut self.extra.glass) = Some(value as u8)
            }
            // A drag is written down when it ends.
            done |= r.released || r.changed() && !r.held;
            if set.is_some() && icon(ui, (label, "reset"), sub(b, b.width() - 28., 3., 28., 28.), Icon::Undo, tr("Reset"), false) {
                *field(&mut self.extra.glass) = None;
                done = true
            }
        }
        if before != self.extra.glass {
            ui.ctx.request_repaint()
        }
        if done {
            self.save()
        }
    }
    pub fn color_settings(&mut self, ui: &mut Ui, query: &str) {
        let searching = !query.trim().is_empty();
        let base = css::base_active();
        let spotify = css::spotify();
        let text = base.text.unwrap_or(WHITE);
        let muted = base.muted.unwrap_or(MUTED);
        let ink = base.ink.unwrap_or(INK);
        let accent = base.accent.unwrap_or(ACCENT);
        let icons = base.icon_color.unwrap_or(muted);
        let background = base.bg_top.unwrap_or(if spotify { Color::BLACK } else { Color::hex(0x211c38) });
        let panels = base.panel.or(base.surface_bg).unwrap_or(Color::hex(0x3c3650));
        let buttons = base
            .button_bg
            .unwrap_or(if spotify { Color::hex(0x2a2a2a) } else { Color::hex(0x4a4163) });
        let button_text = base.button_color.unwrap_or(text);
        let [active_buttons, _, active_button_text] = main_button(&base, false);
        let play_button = base.play_bg.unwrap_or(if spotify { Color::hex(0x1ed760) } else { text });
        let play_icon = base.play_color.unwrap_or(ink);
        let names = [
            "Accent", "Text", "Muted text", "Icons", "Background", "Panels and cards",
            "Buttons", "Button text", "Active buttons", "Active button text",
            "Play button", "Play icon",
        ];
        let all = !searching || settings_hit_any(query, &["Element colors", "colors", "color", "palette"]);
        let any = all || names.iter().any(|name| settings_hit(query, tr(name)));
        if searching && !any {
            return;
        }
        let mut changed = false;
        let mut draw_rows = |ui: &mut Ui, colors: &mut crate::css::ThemeColors, all: bool, changed: &mut bool| {
            macro_rules! row {
                ($key:expr, $field:ident, $fallback:expr) => {
                    if all || settings_hit(query, tr($key)) {
                        *changed |= color_row(ui, $key, tr($key), &mut colors.$field, $fallback);
                    }
                };
            }
            row!("Accent", accent, accent);
            row!("Text", text, text);
            row!("Muted text", muted, muted);
            row!("Icons", icons, icons);
            row!("Background", background, background);
            row!("Panels and cards", panels, panels);
            row!("Buttons", buttons, buttons);
            row!("Button text", button_text, button_text);
            row!("Active buttons", active_buttons, active_buttons);
            row!("Active button text", active_button_text, active_button_text);
            row!("Play button", play_button, play_button);
            row!("Play icon", play_icon, play_icon);
            if !colors.is_empty() && action(ui, tr("Reset colors"), Icon::Undo, false) {
                *colors = Default::default();
                *changed = true;
            }
        };
        if searching {
            settings_mark();
            group(ui, tr("Element colors"));
            draw_rows(ui, &mut self.extra.colors, all, &mut changed);
        } else {
            ui.space(10.);
            Collapsing::new(tr("Element colors")).show(ui, |ui| {
                para(
                    ui,
                    tr("Pick colors for interface elements. They apply to Spotify and Liquid Glass; reset a color to return to the current version's default."),
                );
                draw_rows(ui, &mut self.extra.colors, true, &mut changed);
            });
        }
        if changed {
            css::set_colors(self.extra.colors);
            self.save();
            ui.ctx.request_repaint();
        }
    }
    pub fn setting_switch(&self, ui: &mut Ui, label: &str, value: bool) -> bool {
        self.setting_with(ui, label, 52.).is_some_and(|a| switch(ui, a, label, value))
    }
}
/// What is said below a setting, unless the listener searches for one.
pub fn setting_note(ui: &mut Ui, s: &str, searching: bool) {
    if !searching {
        ui.styled_text(s, TextStyle::new(14.).wrap(ui.available_width()), muted_color());
    }
}
/// The switch at the end of a line of the settings. Returns whether it was pressed.
pub fn switch(ui: &mut Ui, a: Rect, label: &str, mut value: bool) -> bool {
    let r = ui.in_rect(label, sub(a, 0., 3., 52., 32.), |ui| ui.add(Toggle::new(&mut value).scale(0.86).tint(accent_color())));
    ui.ctx.access_label(r.id, label);
    r.changed()
}
impl Desk {
    /// Gives Music the panel of the Spotify version, in the settings and on its page among the themes.
    fn spotify_player(&mut self, ui: &mut Ui) {
        if self.setting_switch(ui, tr("Bring back the Spotify player"), self.extra.spotify_panel) {
            self.extra.spotify_panel ^= true;
            self.save()
        }
        if self.v.settings_query.trim().is_empty() {
            let s = tr("The panel on the right also shows the song that plays with its lyrics, artist and credits. The lyrics button opens the big player.");
            ui.styled_text(s, TextStyle::new(14.).wrap(ui.available_width()), muted_color());
        }
    }
    /// What can be chosen for Music on its page.
    pub fn music_choices(&mut self, ui: &mut Ui) {
        let query = std::mem::take(&mut self.v.settings_query);
        let w = ui.available_width().min(pages::TEXT);
        ui.vertical(w, |ui| {
            ui.spacing = 8.;
            self.light_or_dark(ui);
            self.glass_settings(ui);
            self.spotify_player(ui)
        });
        self.v.settings_query = query
    }
    /// The two sides of Music, in the settings and on its page among the themes.
    pub fn light_or_dark(&mut self, ui: &mut Ui) {
        let labels = Appearance::ALL.map(|a| tr(a.1));
        let size = choice_width(ui, &labels);
        let b = setting_row(ui, tr("Light or dark"), size);
        // With the colors of a theme the window is dark, so they go when another side is chosen.
        let colored = css::theme_has_bg();
        let shown = if colored { Appearance::Dark } else { self.extra.appearance };
        let mut at = Appearance::ALL.iter().position(|a| a.0 == shown).unwrap_or(0);
        if ui.in_rect("appearance", b, |ui| ui.add(Segmented::new(&mut at, &labels).width(b.width()))).changed() {
            self.extra.appearance = Appearance::ALL[at].0;
            if colored {
                self.leave_colors(ui.ctx)
            }
            self.save()
        }
    }
}
/// Liked Songs as an entry of the library, for the places above it.
fn loved() -> LibraryItem {
    LibraryItem { kind: LibraryKind::LikedSongs, ..Default::default() }
}
/// One line of the places. `label` is not translated yet.
fn place(ui: &mut Ui, a: Rect, round: f32, i: Icon, label: &'static str, on: bool) -> bool {
    place_moved(ui, a, round, i, label, on, (true, 0., 1.))
}
/// [`place`], with whether it can be pressed, how far its name has gone to the left, and how much of
/// that can still be seen.
fn place_moved(ui: &mut Ui, a: Rect, round: f32, i: Icon, label: &'static str, on: bool, (live, gone, shown): (bool, f32, f32)) -> bool {
    let id = ui.make_id(label);
    let (clicked, h, down) = if live {
        let (r, h) = hit(ui, label, a, tr(label));
        (r.clicked(), h, press(ui, &r))
    } else {
        // The light of the pointer goes out, it does not vanish.
        let [h, down] = [("hover", Tuning::SNAP), ("down", Tuning::PRESS)].map(|(key, tuning)| ui.ctx.animate_bool(id.with(key), false, tuning));
        (false, h, down)
    };
    let t = ui.ctx.animate_bool(id.with("on"), on, Tuning::SNAP).clamp(0., 1.);
    ui.painter().fill(a.shrink(down * 2.), round, Color::white(0.07 * h * (1. - t)));
    if shown > 0.001 {
        let (opacity, mask) = (ui.opacity, ui.mask);
        if gone > 0. {
            ui.opacity = opacity * shown;
            ui.mask = ui.painter().add_mask(a, round, false, rust_glass::paint::Feather { left: 12., ..Default::default() })
        }
        let b = a.translate(vec2(-gone, 0.));
        ui.painter().icon(vec2(b.left() + 22., b.center().y), 19. - down * 2., i, place_color(i, h, t));
        text_snug(ui, sub(b, 44., 0., b.width() - 52., b.height()), tr(label), 14.5, Weight::Semibold, muted_color().lerp(WHITE, h.max(t)));
        (ui.opacity, ui.mask) = (opacity, mask)
    }
    clicked
}
/// A magnifier that becomes a cross as `t` goes from 0 to 1: its handle grows into one stroke, and
/// its ring is pressed flat into the other. `on` tells which of the two it is for a press.
pub fn search_cross(ui: &mut Ui, a: Rect, t: f32, on: bool) -> bool {
    let label = tr(if on { "Cancel search" } else { "Search in Library" });
    let (r, h) = hit(ui, "search", a, label);
    let down = press(ui, &r);
    let theme = css::active();
    let ground = theme.icon_hover_bg.map_or(Color::white(h * 0.115), |c| c.fade((h * 0.6).min(1.)));
    let color = theme.icon_color.unwrap_or(muted_color()).lerp(text_color(), h);
    let mut p = ui.painter();
    p.fill(a.shrink(down * 2.), Corner::Capsule, ground);
    // Both are drawn on the grid of the icons, 24 wide.
    let scale = a.width() * 0.56 / 24.;
    let at = |x: f32, y: f32| a.center() + vec2(x - 12., y - 12.) * scale;
    let (m, width) = (smoothstep(0.08, 0.92, t), 1.9 * scale);
    let (from, to) = (lerp(15.3, 6., m), lerp(20., 18., m));
    p.line(at(from, from), at(to, to), width, color);
    let (mid, long, short) = (lerp(10.5, 12., m), lerp(6.5, 6. * std::f32::consts::SQRT_2, m), 6.5 * (1. - m));
    if m <= 0. {
        p.arc(at(mid, mid), long * scale, width, 0., std::f32::consts::TAU, color, color)
    } else if short < 0.05 {
        p.line(at(18., 6.), at(6., 18.), width, color)
    } else {
        let point = |n: usize| {
            let (sin, cos) = (n as f32 / 32. * std::f32::consts::TAU).sin_cos();
            let (x, y) = (cos * long * std::f32::consts::FRAC_1_SQRT_2, sin * short * std::f32::consts::FRAC_1_SQRT_2);
            at(mid + x + y, mid - x + y)
        };
        for n in 0..32 {
            p.line(point(n), point(n + 1), width, color)
        }
    }
    drop(p);
    // Not while it is on its way, the pointer is somewhere else by then.
    if r.hovered && !(0.01..0.99).contains(&t) {
        tooltip(ui.ctx, r.id, r.rect, label)
    }
    r.clicked()
}
fn place_color(i: Icon, hover: f32, on: f32) -> Color {
    if i == Icon::Heart { PINK } else { muted_color().lerp(WHITE, hover).lerp(accent_color(), on) }
}
/// Width of the control in most settings lines. Three choices next to each other need the lower
/// limit. The label wraps then.
fn control_width(ui: &Ui) -> f32 {
    (ui.available_width() * 0.47).clamp(190., 266.)
}
/// Width of a [`Segmented`] with these words at its usual size.
fn choice_width(ui: &mut Ui, words: &[&str]) -> f32 {
    let usual = control_width(ui);
    let all: f32 = words.iter().map(|s| ui.ctx.measure(s, 12.8, Weight::Semibold).x + 16.).sum();
    all.ceil().clamp(usual, (ui.available_width() * 0.62).max(usual))
}
/// A settings line with a control of `size` points at its end.
pub fn setting_row(ui: &mut Ui, label: &str, size: f32) -> Rect {
    let w = ui.available_width();
    let l = ui.layout_text(label, &TextStyle::new(15.).weight(Weight::Medium).wrap(w - size - 35.));
    let a = row(ui, (l.size.y + 24.).max(48.).round());
    let mut p = ui.painter();
    let theme = css::active();
    let bg = theme.surface_bg.unwrap_or_else(|| Color::white(0.044));
    let fg = theme.text.unwrap_or(WHITE);
    p.fill(a, 13., bg.fade(theme.surface_opacity.unwrap_or(1.0)));
    p.text(vec2(a.left() + 15., (a.center().y - l.size.y * 0.5).round()), &l, fg);
    drop(p);
    sub(a, w - size - 14., (a.height() * 0.5 - 17.).round(), size, 34.)
}

/// A settings row with a hex label, color swatch and per-color reset.
pub fn color_row(ui: &mut Ui, key: &'static str, label: &str, value: &mut Option<u32>, fallback: Color) -> bool {
    let words = (ui.ctx.measure(tr("Default"), 12., Weight::Medium).x + 12.).ceil().clamp(68., 120.);
    let control = setting_row(ui, label, words + 100.);
    let mut swatch = value.map(Color::hex).unwrap_or(fallback);
    let before = *value;
    let hex = value.map(|v| format!("#{v:06X}")).unwrap_or_else(|| tr("Default").to_string());
    let l = clamp(ui, &hex, 12., Weight::Medium, words - 4., 1);
    ui.painter().text(
        vec2(control.left(), (control.center().y - l.size.y * 0.5).round()),
        &l,
        muted_color(),
    );
    let pick = rect(control.left() + words, control.top() + 2., 46., 30.);
    let r = ui.in_rect(("color-pick", key), pick, |ui| ui.add(ColorPicker::new(&mut swatch)));
    ui.ctx.access_label(r.id, label);
    if css::spotify() {
        // Flat, a color like that of the line could not be seen.
        ui.painter().stroke(r.rect, Corner::Capsule, 1., text_color().fade(0.2))
    }
    let changed = r.changed();
    if changed {
        *value = Some(swatch.to_hex() & 0xffffff);
    }
    if value.is_some() {
        let reset = rect(control.right() - 28., control.top() + 3., 28., 28.);
        if icon(ui, ("color-reset", key), reset, Icon::Undo, tr("Reset"), false) {
            *value = None;
            return true;
        }
    }
    *value != before || changed
}

/// One of several choices. Returns how far it is pointed at, and how far it is chosen.
fn choice(ui: &mut Ui, key: impl std::hash::Hash, a: Rect, label: &str, on: bool) -> (Response, f32, f32) {
    let id = ui.make_id(key);
    let r = ui.interact(id, a, Sense::Click);
    if let Some(n) = ui.access(id, rust_glass::accessibility::Role::RadioButton, a) {
        n.label(label).toggled(on);
    }
    if r.hovered {
        ui.ctx.cursor = rust_glass::context::Cursor::Pointer
    }
    let h = ui.ctx.animate_bool(id.with("hover"), r.hovered, Tuning::SNAP);
    let t = ui.ctx.animate_bool(id.with("on"), on, Tuning::SNAP);
    (r, h, t.clamp(0., 1.))
}

fn group(ui: &mut Ui, s: &str) {
    ui.space(14.);
    section_title(ui, s)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn library_lines_say_each_thing_once_and_hide_generated_names() {
        let line = |kind, subtitle: &str| item_line(&LibraryItem { kind, subtitle: subtitle.into(), ..Default::default() });
        assert_eq!(line(LibraryKind::Artist, "Artist"), "Artist");
        assert_eq!(line(LibraryKind::Playlist, "31abcdefghijklmnopqrstuvw0xy"), "Playlist");
        assert_eq!(line(LibraryKind::Playlist, "Loop Collective"), "Playlist, Loop Collective");
        assert_eq!(line(LibraryKind::Album, "Vera Lund"), "Album, Vera Lund");
        let counted = |kind| item_line(&LibraryItem { kind, count: Some(4), ..Default::default() });
        assert_eq!(counted(LibraryKind::LikedSongs), "4 songs");
        assert_eq!(counted(LibraryKind::Folder), "Folder");
    }
    #[test]
    fn filters_by_kind_and_text_and_keeps_pins_on_top() {
        let item = |name: &str, kind, pinned| LibraryItem { name: name.into(), uri: name.into(), kind, pinned, ..Default::default() };
        let all = [item("Ochre", LibraryKind::Album, false), item("Road", LibraryKind::Playlist, false), item("Дорога", LibraryKind::Playlist, true)];
        let names = |kind, q| filter(all.iter(), kind, q, LibrarySort::Recents).into_iter().map(|i| i.name).collect::<Vec<_>>();
        assert_eq!(names(None, ""), ["Дорога", "Ochre", "Road"], "without dates the order stays as it came");
        assert_eq!(names(Some(0), ""), ["Дорога", "Road"]);
        assert_eq!(names(None, " дОРо "), ["Дорога"]);
        assert!(names(Some(2), "").is_empty());
        let vera = LibraryItem { subtitle: "Artist".into(), ..item("Vera", LibraryKind::Artist, false) };
        assert!(filter([vera].iter(), None, "artist", LibrarySort::Name).is_empty(), "every artist is an Artist");
        let twice = [item("Road", LibraryKind::Playlist, false), item("Road", LibraryKind::Playlist, false)];
        assert_eq!(filter(twice.iter(), None, "road", LibrarySort::Name).len(), 1, "a list and its folder both have it");
    }
    #[test]
    fn sorts_the_library_four_ways() {
        let item = |name: &str, kind, by: &str, added: &str, played: &str| LibraryItem { name: name.into(), kind, subtitle: by.into(), added_at: added.into(), played_at: played.into(), ..Default::default() };
        let all = [
            item("Mix", LibraryKind::Playlist, "You", "2026-01-05T00:00:00Z", ""),
            item("Trips", LibraryKind::Folder, "", "", ""),
            item("ember", LibraryKind::Album, "Vera Lund", "2026-01-01T00:00:00Z", "2026-02-01T00:00:00Z"),
            item("Night Ferry", LibraryKind::Artist, "Artist", "2026-01-09T00:00:00Z", ""),
            item("Liked Songs", LibraryKind::LikedSongs, "", "", ""),
            item("Coast", LibraryKind::Playlist, "31abcdefghijklmnopqrstuvw0xy", "2026-01-03T00:00:00Z", "2025-12-01T00:00:00Z"),
        ];
        let names = |sort| filter(all.iter(), None, "", sort).into_iter().map(|i| i.name).collect::<Vec<_>>();
        assert_eq!(names(LibrarySort::Recents), ["Liked Songs", "ember", "Night Ferry", "Mix", "Coast", "Trips"]);
        assert_eq!(names(LibrarySort::Added), ["Liked Songs", "Night Ferry", "Mix", "Coast", "ember", "Trips"]);
        assert_eq!(names(LibrarySort::Name), ["Coast", "ember", "Liked Songs", "Mix", "Night Ferry", "Trips"]);
        assert_eq!(names(LibrarySort::Creator), ["Liked Songs", "Mix", "Night Ferry", "ember", "Coast", "Trips"], "a generated name is no creator");
    }
    #[test]
    fn what_is_dragged_has_the_colors_of_the_theme() {
        let far = |a: Color, b: Color| (a.r - b.r).abs().max((a.g - b.g).abs()).max((a.b - b.b).abs());
        let mut seen = Vec::new();
        for skin in [Skin::Glass, Skin::Spotify, Skin::Apple] {
            css::set_skin(skin);
            for accent in [None, Some(0xffa6c9), Some(0xff9b6a), Some(0xebbcba), Some(0xff3b48), Some(0xffffff)] {
                css::set_theme(css::CustomTheme { accent: accent.map(Color::hex), ..Default::default() }, false);
                let (joins, leaves) = (Held::Joins.color(false).unwrap(), Held::Leaves.color(false).unwrap());
                assert!(Held::Rests.color(false).is_none() && far(joins, leaves) > 0.2, "{skin:?} {accent:x?}");
                assert!(accent.is_none_or(|a| joins == Color::hex(a)), "{skin:?} {accent:x?}");
                if accent.is_none() {
                    seen.extend([joins, leaves])
                }
            }
        }
        css::set_theme(Default::default(), false);
        css::set_skin(Skin::Glass);
        for (n, a) in seen.iter().enumerate() {
            assert!(seen[..n].iter().all(|b| a != b), "no version has a color of another")
        }
    }
    #[test]
    fn what_is_dragged_stays_in_the_hand() {
        let (s, size) = (rect(0., 0., 800., 600.), PLATE);
        for hold in [PLATE_GRIP, PLATE_CORNER, vec2(14., 10.), vec2(222., 46.)] {
            for p in [vec2(1., 1.), vec2(400., 300.), vec2(799., 599.)] {
                let a = plate_at(p, hold, size, s, 0.);
                assert!(a.contains(p) && (p - a.min - hold).length() < 0.01, "{p:?} {hold:?}");
            }
            for p in [vec2(-90., 300.), vec2(900., 300.), vec2(400., 700.)] {
                let a = plate_at(p, hold, size, s, 1.);
                assert!(a.left() >= 8. && a.right() <= 792. && a.bottom() <= 592., "{p:?}: what it does is seen in the window");
            }
        }
    }
    #[test]
    fn rows_go_between_others_and_not_where_they_are() {
        use changes::Position::*;
        let uids: Vec<String> = "abcdef".chars().map(String::from).collect();
        let place = |uids: &[String], moving: &str, slot| {
            let moving: Vec<String> = moving.chars().map(String::from).collect();
            match place_between(uids, &moving.iter().map(String::as_str).collect(), slot) {
                None => "stays".into(),
                Some(Top) => "top".into(),
                Some(Bottom) => "bottom".into(),
                Some(AfterUid(u)) => format!("after {u}"),
                Some(BeforeUid(u)) => format!("before {u}"),
            }
        };
        for (moving, slot, wanted) in [
            ("c", 0, "top"), ("c", 1, "after a"), ("c", 2, "stays"), ("c", 3, "stays"), ("c", 4, "after d"), ("c", 6, "after f"), ("a", 0, "stays"), ("f", 6, "stays"),
            // Several of them, together or apart, come together where they go.
            ("bc", 2, "stays"), ("bc", 3, "stays"), ("bc", 4, "after d"), ("bd", 3, "after c"), ("bd", 2, "after a"), ("ab", 1, "stays"), ("ac", 1, "top"), ("abcdef", 3, "stays"), ("x", 3, "stays"),
        ] {
            assert_eq!(place(&uids, moving, slot), wanted, "{moving} {slot}");
        }
        // Rows without an id yet are no neighbors.
        let mut new = uids.clone();
        new[3].clear();
        assert_eq!(place(&new, "a", 4), "before e");
        new[4].clear();
        assert_eq!(place(&new, "a", 4), "stays");
    }
    #[test]
    fn dragged_songs_join_own_playlists_and_leave_only_those() {
        let song = |uri: &str| Track { uri: uri.into(), ..Default::default() };
        let carried = |uris: &[&str], list: &str, rows: &[&str]| Carried { from: Arc::new(Origin { name: String::new(), uri: list.into(), tracks: Vec::new(), at: 0 }), hold: PLATE_GRIP, lead: 0., tracks: uris.iter().map(|u| song(u)).collect(), list: list.into(), rows: rows.iter().map(|r| r.to_string()).collect() };
        let list = |uri: &str, by: &str| LibraryItem { uri: uri.into(), kind: LibraryKind::Playlist, subtitle: by.into(), ..Default::default() };
        let (here, other, theirs) = (list("spotify:playlist:here", "You"), list("spotify:playlist:other", "You"), list("spotify:playlist:theirs", "Spotify"));

        let own = carried(&["spotify:track:a"], &here.uri, &["uid"]);
        assert!(own.joins(&other).is_some() && own.joins(&loved()).is_some());
        assert!(own.joins(&here).is_none(), "it is there already");
        assert!(own.joins(&theirs).is_none(), "not the listener's");
        assert!(own.joins(&LibraryItem { kind: LibraryKind::Folder, ..Default::default() }).is_none());
        assert_eq!(own.leaves(), Some(tr("Remove from playlist")));

        assert!(carried(&["spotify:track:a"], &theirs.uri, &[]).leaves().is_none(), "nothing leaves the list of somebody else");
        let local = carried(&["spotify:local:a"], &here.uri, &["uid"]);
        assert!(local.joins(&other).is_none() && local.leaves().is_some(), "a file cannot be added, but taken out");

        let two = carried(&["spotify:track:a", "spotify:track:b"], LIKED, &[]);
        assert!(two.joins(&other).is_some() && two.joins(&loved()).is_none() && two.leaves().is_none(), "songs are liked one at a time");
        assert_eq!(carried(&["spotify:track:a"], LIKED, &[]).leaves(), Some(tr("Remove from Liked Songs")));
    }
}
