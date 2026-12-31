use super::*;
pub use crate::i18n::Language;
pub use rustify_core::spclient::AudioQuality;
pub use rustify_core::VolumeLevel;

pub const LIKED: &str = COLLECTION_TRACKS_URI;
pub const LOCAL: &str = "rustify:files";
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Route {
    Home(String),
    Search(String),
    Library(String),
    Item(String, u64),
    Recents(u64),
    /// What was listened to on this computer.
    Stats,
    /// From one song to another.
    Journey,
    /// What is on near the town of the listener.
    Concerts,
    /// One concert.
    Concert(String),
    /// Where this artist plays, and what of that is near this place.
    Tour(String, String),
    Files,
    Themes,
    /// One theme, by the name of its file. Without a name it is the usual colors.
    Theme(String),
    Settings,
    Profile,
    Lyrics(String),
    User(String),
    /// A grid of cards opened from a shelf's "Show all" button.
    Cards(String),
    /// All records of this artist with their songs.
    Records(String),
    /// The page of a genre, a mood or a topic, or one whole section of such a page.
    Genre(String),
    /// The books of an author.
    Author(String),
    /// A whole shelf of Home.
    Section(String),
    /// A whole shelf of an artist.
    Shelf(String, ArtistShelf),
}
/// Stands for the new releases of followed artists, in the place of a category of Home.
pub const WHATS_NEW: &str = "whats-new";
impl Route {
    pub fn home() -> Self {
        Self::Home(String::new())
    }
    pub fn library() -> Self {
        Self::Library(String::new())
    }
    pub fn item(u: &str) -> Self {
        Self::Item(if u == LIKED_SONGS_URI { LIKED } else { u }.into(), 0)
    }
    /// Whether it needs nothing from Spotify, so that there is no page to load.
    pub fn is_local(&self) -> bool {
        matches!(self, Self::Settings | Self::Themes | Self::Theme(_) | Self::Stats | Self::Journey | Self::Concerts)
    }
    pub fn uri(&self) -> &str {
        match self {
            Self::Item(u, _) | Self::Library(u) | Self::Genre(u) => u,
            Self::Files => LOCAL,
            _ => "",
        }
    }
    /// The page of a genre. Its address has two forms, and which of them Spotify answers is told by the id.
    pub fn genre(id: &str) -> Self {
        let plain = |id: &str| id.len() == 22 && id.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c));
        Self::Genre(match id.strip_prefix("section") {
            Some(id) if plain(id) => format!("spotify:section:{id}"),
            _ if plain(id) => format!("spotify:page:{id}"),
            _ => format!("spotify:genre:{id}"),
        })
    }
    /// Where a shelf of Home leads that shows only the first of its cards.
    pub fn whole(s: &HomeSection) -> Option<Self> {
        if s.recent {
            return Some(Self::Recents(0));
        }
        if s.uri == once::PLAYED {
            return Some(Self::Stats);
        }
        if s.cards.len() == 1 {
            // Spotify has nothing more behind a single recommendation.
            return None;
        }
        Self::link(&s.uri).filter(|r| matches!(r, Self::Genre(_) | Self::Section(_)))
    }
    pub fn link(raw: &str) -> Option<Self> {
        const KINDS: [&str; 17] = ["author", "prerelease", "track", "playlist", "artist", "album", "episode", "show", "collection", "audiobook", "chapter", "user", "genre", "page", "section", "concert", "concerts"];
        let raw = raw.trim();
        let uri = if let Some(link) = raw.strip_prefix("https://open.spotify.com/") {
            // A language or the word "embed" may come first.
            let parts: Vec<&str> = link.split(['?', '#']).next()?.trim_matches('/').split('/').collect();
            let at = parts.iter().position(|p| KINDS.contains(p))?;
            format!("spotify:{}", parts[at..].join(":"))
        } else {
            raw.to_owned()
        };
        if rustify_core::dj::is_uri(&uri) {
            return Some(Self::item(rustify_core::dj::URI));
        }
        let mut parts = uri.split(':');
        if parts.next() != Some("spotify") {
            return None;
        }
        if matches!(uri.as_str(), concerts::URI | "spotify:app:concerts") {
            return Some(Self::Concerts);
        }
        let k = parts.next()?;
        let id = parts.next()?;
        if k == "user" && parts.clone().next().is_none() {
            return Some(Self::User(format!("spotify:user:{}", person(id)?)));
        }
        let plain = |id: &str| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
        if !plain(id) {
            return None;
        }
        let artist = || format!("spotify:artist:{id}");
        Some(match (k, parts.next()) {
            ("user", Some("folder")) => Self::Library(uri),
            // The lists of a listener used to have their name in the address.
            ("user", Some("playlist")) => Self::item(&format!("spotify:playlist:{}", parts.next().filter(|id| plain(id))?)),
            ("user", Some("collection")) => Self::item(LIKED),
            ("user", _) => Self::User(format!("spotify:user:{id}")),
            ("genre" | "page", _) => Self::genre(id),
            ("author", _) => Self::Author(format!("spotify:author:{id}")),
            ("section", _) => Self::Section(format!("spotify:section:{id}")),
            ("artist", Some("related")) => Self::Shelf(artist(), ArtistShelf::Related),
            ("artist", Some("appears-on")) => Self::Shelf(artist(), ArtistShelf::AppearsOn),
            ("artist", Some("featuring")) => Self::Shelf(artist(), ArtistShelf::Featuring),
            ("artist", Some("discography")) => Self::Records(artist()),
            ("artist", Some("concerts")) => Self::Tour(artist(), String::new()),
            ("concert", _) => Self::Concert(format!("spotify:concert:{id}")),
            ("audiobook", _) => Self::item(&format!("spotify:show:{id}")),
            ("chapter", _) => Self::item(&format!("spotify:episode:{id}")),
            ("track" | "playlist" | "artist" | "album" | "episode" | "show" | "collection" | "prerelease", _) => Self::item(&format!("spotify:{k}:{id}")),
            _ => return None,
        })
    }
}

/// The name in a link to a profile. It may hold any letter, which links write as `%C3%A9`.
fn person(id: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut rest = id.bytes();
    while let Some(b) = rest.next() {
        out.push(if b == b'%' {
            let hex = [rest.next()?, rest.next()?];
            u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?
        } else {
            b
        });
    }
    let name = String::from_utf8(out).ok()?;
    (!name.is_empty() && !name.contains(|c: char| c.is_control() || c.is_whitespace() || "/:?#%".contains(c))).then_some(name)
}

#[derive(Clone)]
pub enum Page {
    Home(HomeData),
    Browse(Vec<BrowseCard>),
    Genre(GenrePage),
    Search(SearchData),
    Library(LibraryV3),
    List(PlaylistPage),
    Album(AlbumPage),
    Artist(ArtistPage),
    Show(ShowPage, Vec<Track>),
    Episode(podcast::Episode),
    /// A record that is not out yet.
    Coming(rustify_core::prerelease::Announced),
    Track(Track),
    Recent(RecentsPage),
    Files(Vec<Track>),
    Profile(actions::UserProfile),
    Lyrics(lyrics::Lyrics),
    User(UserProfileView),
    Cards(CardPage),
    Records(ArtistPage),
    Concert(Box<rustify_core::concerts::ConcertPage>),
    Tour(rustify_core::concerts::Tour),
}
/// All the cards of one shelf on their own page.
#[derive(Clone, Default)]
pub struct CardPage {
    pub title: String,
    pub subtitle: String,
    pub cards: Vec<Card>,
    /// Some of them were asked for and did not come.
    pub cut: bool,
    /// The page it was opened from, when that has a shelf of them.
    pub from: Option<(Route, Shelf)>,
}
/// Where a shelf has its title and the covers in view.
#[derive(Clone, Default)]
pub struct Shelf {
    pub title: Rect,
    pub tiles: Vec<(usize, Rect)>,
}
/// The covers of a shelf on their way to the page with all of them, or back.
#[derive(Clone)]
pub struct Flight {
    /// The page with all of them.
    pub page: Route,
    /// Title of the shelf.
    pub title: String,
    pub shelf: Shelf,
    pub back: bool,
}
impl Page {
    /// Whether some of what belongs on it could not be loaded.
    pub fn is_cut(&self) -> bool {
        match self {
            Self::Records(a) => a.cut,
            Self::Genre(g) => g.cut,
            Self::Cards(c) => c.cut,
            _ => false,
        }
    }
    pub fn playback(&self) -> Option<(&str, &str, &[Track])> {
        Some(match self {
            Self::List(p) => (item_title(&p.uri, &p.title), &p.uri, &p.tracks),
            Self::Album(p) => (&p.title, &p.uri, &p.tracks),
            Self::Artist(p) => (&p.name, &p.uri, &p.top_tracks),
            Self::Show(p, ts) => (&p.show.name, &p.show.uri, ts),
            Self::Track(t) => (&t.title, &t.uri, std::slice::from_ref(t)),
            Self::Files(ts) => (tr("Local Files"), LOCAL, ts),
            // The results of a search are no list to listen to.
            _ => return None,
        })
    }
    pub fn color(&self) -> Option<u32> {
        match self {
            Self::List(p) => p.color,
            Self::Album(p) => p.color,
            Self::Artist(p) => p.color,
            Self::Show(p, _) => p.show.color,
            Self::Episode(e) => e.color,
            Self::Coming(a) => a.color,
            Self::Track(t) => t.color,
            Self::Genre(g) => g.color,
            _ => None,
        }
    }
    /// What the play button of a genre starts: the first list on its page.
    pub fn first_list(&self) -> Option<&str> {
        let Self::Genre(g) = self else { return None };
        let mut cards = g.sections.iter().flat_map(|s| &s.shelf.cards);
        cards.find(|c| matches!(Route::link(&c.uri), Some(Route::Item(..)))).map(|c| c.uri.as_str())
    }
}

/// Local playlist cover art, keyed by the playlist URI. The image is copied
/// into the app's data dir and loaded by the worker without network requests.
pub fn playlist_cover_art(path: &str) -> ImageSet {
    ImageSet {
        sources: vec![ImageSource {
            url: format!("rustify-cover:{path}"),
            width: Some(640),
            height: Some(640),
        }],
    }
}

pub fn apply_playlist_covers(page: &mut Page, covers: &HashMap<String, String>) {
    let mut card = |c: &mut Card| {
        if let Some(path) = covers.get(&c.uri) {
            c.art = playlist_cover_art(path);
        }
    };
    match page {
        Page::List(l) => {
            if let Some(path) = covers.get(&l.uri) {
                l.art = playlist_cover_art(path);
            }
        }
        Page::Library(l) => {
            for item in &mut l.items {
                if item.kind == LibraryKind::Playlist {
                    if let Some(path) = covers.get(&item.uri) {
                        item.art = playlist_cover_art(path);
                    }
                }
            }
        }
        Page::Genre(g) => {
            for section in &mut g.sections {
                for c in &mut section.shelf.cards {
                    card(c);
                }
            }
        }
        Page::Home(h) => {
            for section in &mut h.sections {
                for c in &mut section.cards {
                    card(c);
                }
            }
        }
        Page::Search(s) => {
            if let Some(TopResult::Card(c)) = s.top.as_mut() {
                card(c);
            }
            for c in &mut s.playlists {
                card(c);
            }
        }
        Page::Recent(r) => {
            for item in &mut r.items {
                if let Some(path) = covers.get(&item.uri) {
                    item.art = playlist_cover_art(path);
                }
            }
        }
        _ => {}
    }
}

/// Keeps what the player asks of the window apart from what the listener does with its green button.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WholeScreen {
    /// The player has the whole screen.
    has: bool,
    /// The window is on its way there for the player.
    sent: bool,
    /// The window had the whole screen before the player asked, so it keeps it afterwards.
    was: bool,
}
impl WholeScreen {
    /// Where the window has to go when the player `wants` the whole screen or not and the window is
    /// there or not (`now`). The second is whether the player still has it, or will.
    pub fn step(&mut self, wants: bool, now: bool) -> (Option<bool>, bool) {
        match (wants, self.has, now) {
            (true, false, false) => {
                self.sent = true;
                (Some(true), true)
            }
            (true, false, true) => {
                *self = Self { has: true, sent: false, was: !self.sent };
                (None, true)
            }
            (true, true, true) => (None, true),
            (false, true, true) if !self.was => (Some(false), false),
            // It left, or the green button took it back, or there was nothing to do.
            (false, false, _) | (_, true, _) => {
                *self = Self::default();
                (None, false)
            }
        }
    }
}
#[test]
fn the_whole_screen_belongs_to_who_asked_for_it() {
    let mut s = WholeScreen::default();
    assert_eq!(s.step(false, true), (None, false), "the green button may have it");
    assert_eq!(s.step(true, true), (None, true));
    assert_eq!(s.step(false, true), (None, false), "and keeps it after the player");
    s.step(false, false);
    assert_eq!(s.step(true, false), (Some(true), true));
    assert_eq!(s.step(true, true), (None, true));
    assert_eq!(s.step(false, true), (Some(false), false), "the player gives back what it took");
    assert_eq!(s.step(false, false), (None, false));
    (s.step(true, false), s.step(true, true));
    assert_eq!(s.step(true, false), (None, false), "the green button took it back");
    assert_eq!(s, WholeScreen::default());
}
#[derive(Clone, Copy, Debug, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub enum Pane {
    #[default]
    None,
    Queue,
    Lyrics,
    Connect,
    AudioOutput,
    Details,
    /// What the people the listener follows are playing.
    Friends,
    Jam,
}
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Transition {
    #[default]
    None,
    Reveal,
    Slide(f32),
    SlideX(f32),
    Morph,
    /// Covers fly between a shelf and the page with all of them, see [`Flight`].
    Unfold,
}
pub const MORPH_DURATION: f64 = 0.26;
/// How long a cover flies, and all of them together: one starts after the other.
pub const FLIGHT: f64 = 0.36;
pub const UNFOLD: f64 = 0.54;
pub const PAGE_FADE: f64 = 0.26;
pub const SPINNER_FADE: f64 = 0.26;
#[derive(Clone)]
pub struct CoverMorph {
    pub art: ImageSet,
    /// Whether the cover is a circle where the flight starts and where it ends.
    pub round: [bool; 2],
    pub fallback: Icon,
    pub from: Rect,
    pub to: Rect,
    pub dest_route: Route,
    pub at: f64,
    pub reverse: bool,
}
#[derive(Clone)]
pub struct MorphBack {
    pub origin: Route,
    pub dest: Route,
    pub art: ImageSet,
    /// Whether the cover is a circle in the card and on the page.
    pub round: [bool; 2],
    pub fallback: Icon,
    pub card: Rect,
    pub hero: Option<Rect>,
}
#[derive(Clone)]
pub struct ArtistModal {
    pub uri: String,
    pub gallery: usize,
    pub pending: Option<usize>,
    pub dir: f32,
    pub at: f64,
    pub opened: f64,
    pub closing_at: Option<f64>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FpsLimit {
    Fps60,
    Fps90,
    #[default]
    #[serde(alias = "Monitor")]
    Adaptive,
}
impl FpsLimit {
    pub fn interval(self) -> Option<std::time::Duration> {
        match self {
            Self::Fps60 => Some(std::time::Duration::from_micros(16_666)),
            Self::Fps90 => Some(std::time::Duration::from_micros(11_111)),
            Self::Adaptive => None,
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ArtworkQuality {
    Low,
    #[default]
    Default,
    Highest,
}
impl ArtworkQuality {
    pub const ALL: [Self; 3] = [Self::Low, Self::Default, Self::Highest];

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Default => "Default",
            Self::Highest => "Highest",
        }
    }
}
/// Whether windows of the Apple Music version are light or dark.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Appearance {
    /// As the rest of the system.
    #[default]
    System,
    Light,
    Dark,
}
impl Appearance {
    pub const ALL: [(Self, &'static str); 3] = [(Self::System, "System"), (Self::Light, "Light"), (Self::Dark, "Dark")];
}
/// The versions of the interface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Skin {
    #[default]
    Glass,
    Spotify,
    Apple,
}
impl Skin {
    pub const ALL: [(Self, &'static str); 3] = [(Self::Apple, "Apple Music"), (Self::Spotify, "Spotify"), (Self::Glass, "Liquid Glass")];
}
/// How the line that is being sung lights up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum LyricMode {
    Word,
    Line,
    #[default]
    Fill,
}
impl LyricMode {
    pub const ALL: [(Self, &'static str); 3] = [(Self::Word, "By word"), (Self::Line, "By line"), (Self::Fill, "Fill")];
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum CloseBehavior {
    #[default]
    MinimizeToTray,
    Quit,
}
/// Whose activity Discord shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum DiscordSource {
    /// Rustify's own, sent to the Discord app on this computer.
    #[default]
    Rustify,
    /// The one Discord gets from the Spotify account. Services like Lanyard read it too.
    Spotify,
}
/// How the library column shows what is saved.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum LibraryView {
    CompactList,
    #[default]
    List,
    CompactGrid,
    Grid,
}
impl LibraryView {
    pub const ALL: [(Self, &'static str, Icon); 4] = [
        (Self::CompactList, "Compact list", Icon::ListCompact),
        (Self::List, "Default list", Icon::List),
        (Self::CompactGrid, "Compact grid", Icon::GridSmall),
        (Self::Grid, "Default grid", Icon::Grid),
    ];
    pub fn icon(self) -> Icon {
        match self {
            Self::List if css::spotify() => Icon::Listing,
            _ => Self::ALL[self as usize].2,
        }
    }
}
/// Order of the library. Pinned entries stay on top in all of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum LibrarySort {
    #[default]
    Recents,
    Added,
    Name,
    Creator,
    /// Only for the page of albums, see [`CardOrder`]. The menu of the library does not have it.
    Year,
}
impl LibrarySort {
    pub const ALL: [(Self, &'static str); 4] = [(Self::Recents, "Recents"), (Self::Added, "Recently added"), (Self::Name, "Alphabetical"), (Self::Creator, "Creator")];
}
/// The order of the page of albums or of playlists in the Apple Music version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CardOrder {
    pub key: LibrarySort,
    /// What decides next: the year, and not the artist.
    pub by_year: bool,
    pub desc: bool,
}
impl CardOrder {
    /// What was used, saved or released last comes first.
    pub fn new(key: LibrarySort) -> Self {
        Self { key, by_year: false, desc: matches!(key, LibrarySort::Recents | LibrarySort::Added | LibrarySort::Year) }
    }
}
/// The chips with moods and genres above the liked songs.
#[derive(Default)]
pub struct Moods {
    pub chips: Vec<rustify_core::moods::Mood>,
    /// The tags of the songs that Spotify was asked about.
    pub tags: HashMap<String, Vec<String>>,
    /// For how many songs that was, on this visit of the page.
    pub asked: Option<usize>,
    /// When the chips arrived.
    pub since: Option<Instant>,
    /// What the chip that is pressed looks for.
    pub on: Option<String>,
}
/// The order of a list, and the mood its songs have.
pub type ListLook = (PlaylistSortSetting, Option<String>);
/// What the button with three lines puts in order: the songs of a list, or the covers of a page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sorted {
    /// `plays` tells whether Spotify counted how often these songs were played.
    Songs { uri: String, liked: bool, plays: bool },
    Cards(apple::Place),
    /// The discography of an artist.
    Records,
    /// The episodes of this podcast.
    Episodes(String),
}
/// Sizes of the interface, the same steps as in Spotify. The usual one is in the middle.
const ZOOM: [f32; 7] = [0.7, 0.8, 0.9, 1., 1.1, 1.2, 1.3];
/// Steps there are in either direction.
pub const ZOOM_STEPS: i8 = 3;
/// The factor `steps` away from the usual size.
pub fn zoom(steps: i8) -> f32 {
    ZOOM[(ZOOM_STEPS + steps.clamp(-ZOOM_STEPS, ZOOM_STEPS)) as usize]
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaylistSort {
    #[default]
    Custom,
    Title,
    Artist,
    Album,
    Added,
    Duration,
    /// How often everybody played it.
    Plays,
    /// How often it was played on this computer.
    Mine,
    Released,
    Tempo,
    Key,
    /// In how many of the listener's other playlists it is.
    Lists,
    Stars,
    Tags,
    /// Who put it into the playlist.
    By,
}
impl PlaylistSort {
    pub fn default_desc(self) -> bool {
        matches!(self, Self::Added | Self::Plays | Self::Mine | Self::Released | Self::Lists | Self::Stars | Self::Tags)
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PlaylistSortSetting {
    pub key: PlaylistSort,
    pub desc: bool,
}
impl PlaylistSortSetting {
    pub fn new(key: PlaylistSort) -> Self {
        Self {
            key,
            desc: key.default_desc(),
        }
    }
    /// The order after a press on the name of the column `key`: first one way, then the other, and then
    /// back to `usual`. After the titles come the artists, who have no column of their own in most lists.
    pub fn after_press(self, key: PlaylistSort, usual: Self) -> Self {
        let both = |key: PlaylistSort| [false, true].map(|turn| Self { key, desc: key.default_desc() != turn });
        let steps = match key {
            PlaylistSort::Title => [both(key), both(PlaylistSort::Artist)].concat(),
            _ => both(key).to_vec(),
        };
        match steps.iter().position(|s| *s == self) {
            Some(n) => steps.get(n + 1).copied().unwrap_or(usual),
            None => steps[0],
        }
    }
}
pub const PLAYLIST_SORTS: [PlaylistSort; 6] = [
    PlaylistSort::Custom,
    PlaylistSort::Title,
    PlaylistSort::Artist,
    PlaylistSort::Album,
    PlaylistSort::Added,
    PlaylistSort::Duration,
];
/// An entry that was hidden from the sidebar of the Apple Music version.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SideHidden {
    /// The part it belongs to, and what it is called in [`Extras::side_order`].
    pub group: String,
    pub key: String,
    pub label: String,
}
/// Order of a podcast's episodes. Oldest first unless the listener picks otherwise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EpisodeSort {
    #[default]
    Oldest,
    Newest,
}
impl EpisodeSort {
    pub const ALL: [Self; 2] = [Self::Oldest, Self::Newest];
    pub fn label(self) -> &'static str {
        match self {
            Self::Oldest => tr("Oldest first"),
            Self::Newest => tr("Newest first"),
        }
    }
}
pub const LIKED_SORTS: [PlaylistSort; 5] = [
    PlaylistSort::Added,
    PlaylistSort::Title,
    PlaylistSort::Artist,
    PlaylistSort::Album,
    PlaylistSort::Duration,
];
pub fn playlist_sort_label(key: PlaylistSort, liked: bool) -> &'static str {
    match key {
        PlaylistSort::Custom => tr("Custom order"),
        PlaylistSort::Title => tr("Title"),
        PlaylistSort::Artist => tr("Artist"),
        PlaylistSort::Album => tr("Album"),
        PlaylistSort::Added if liked => tr("Recently added"),
        PlaylistSort::Added => tr("Added to playlist"),
        PlaylistSort::Duration => tr("Duration"),
        PlaylistSort::Plays => tr("Plays"),
        PlaylistSort::Mine => tr("Your plays"),
        PlaylistSort::Released => tr("Release date"),
        PlaylistSort::Tempo => tr("BPM"),
        PlaylistSort::Key => tr("Key"),
        PlaylistSort::Lists => tr("Playlists"),
        PlaylistSort::Stars => tr("Your stars"),
        PlaylistSort::Tags => tr("Your tags"),
        PlaylistSort::By => tr("Added by"),
    }
}
#[test]
fn a_column_sorts_both_ways_and_then_not_at_all() {
    use PlaylistSort::*;
    let steps = |from: PlaylistSortSetting, key| {
        let next = |s: &PlaylistSortSetting| Some(s.after_press(key, from));
        std::iter::successors(next(&from), next).take_while(|s| *s != from).map(|s| (s.key, s.desc)).collect::<Vec<_>>()
    };
    let own = PlaylistSortSetting::default();
    assert_eq!(steps(own, Title), [(Title, false), (Title, true), (Artist, false), (Artist, true)]);
    assert_eq!(steps(own, Artist), [(Artist, false), (Artist, true)]);
    assert_eq!(steps(own, Plays), [(Plays, true), (Plays, false)], "the most played ones first");
    // Liked Songs are in the order of their dates anyway.
    assert_eq!(steps(PlaylistSortSetting::new(Added), Added), [(Added, false)]);
}
pub fn playlist_sort_order(tracks: &[Track], setting: PlaylistSortSetting) -> Vec<usize> {
    let mut order: Vec<usize> = (0..tracks.len()).collect();
    if setting.key == PlaylistSort::Custom || tracks.len() < 2 {
        return order;
    }
    let desc = setting.desc;
    order.sort_by(|&ia, &ib| {
        let a = &tracks[ia];
        let b = &tracks[ib];
        let cmp = match setting.key {
            PlaylistSort::Custom => std::cmp::Ordering::Equal,
            PlaylistSort::Title => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
            PlaylistSort::Artist => a
                .artist_names
                .to_lowercase()
                .cmp(&b.artist_names.to_lowercase()),
            PlaylistSort::Album => {
                let an = a.album.as_ref().map_or("", |x| x.name.as_str());
                let bn = b.album.as_ref().map_or("", |x| x.name.as_str());
                an.to_lowercase().cmp(&bn.to_lowercase())
            }
            PlaylistSort::Added => {
                return match (a.added_at.is_empty(), b.added_at.is_empty()) {
                    (true, true) => std::cmp::Ordering::Equal,
                    (true, false) => std::cmp::Ordering::Greater,
                    (false, true) => std::cmp::Ordering::Less,
                    _ if desc => b.added_at.cmp(&a.added_at),
                    _ => a.added_at.cmp(&b.added_at),
                };
            }
            PlaylistSort::Duration => a.duration_ms.cmp(&b.duration_ms),
            // Songs without a number come last either way.
            PlaylistSort::Plays => {
                return match (a.playcount, b.playcount) {
                    (Some(a), Some(b)) if desc => b.cmp(&a),
                    (Some(a), Some(b)) => a.cmp(&b),
                    (a, b) => b.is_some().cmp(&a.is_some()),
                };
            }
            // Nobody knows them from the song alone, see [`Desk::song_order`].
            PlaylistSort::Mine | PlaylistSort::Released | PlaylistSort::Tempo | PlaylistSort::Key | PlaylistSort::Lists | PlaylistSort::Stars | PlaylistSort::Tags | PlaylistSort::By => std::cmp::Ordering::Equal,
        };
        if desc {
            cmp.reverse()
        } else {
            cmp
        }
    });
    order
}
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Extras {
    /// Version of the interface. `None` until the listener has chosen one.
    pub skin: Option<Skin>,
    #[serde(default)]
    pub appearance: Appearance,
    /// Change it with [`icons::set`].
    #[serde(deserialize_with = "crate::icons::known")]
    pub icon: crate::icons::AppIcon,
    pub last_volume: Option<f32>,
    /// The volume of every output of this computer, by its id.
    pub output_volumes: HashMap<String, f32>,
    /// Go on with another output when the one that plays goes away.
    pub plays_on: bool,
    /// The music makes room for other programs, but not for these: what the system calls them, and their names.
    pub make_room: bool,
    pub loud_for: std::collections::BTreeMap<String, String>,
    /// What the dot has told once and for all, one bit for each.
    pub reasons_seen: u8,
    pub history: Vec<String>,
    /// Songs played here, the latest first.
    pub played: Vec<RecentItem>,
    pub discord: bool,
    pub discord_migrated: bool,
    pub discord_source: DiscordSource,
    pub canvas: bool,
    pub canvas_migrated: bool,
    pub reduce: bool,
    /// The library is folded to covers.
    pub compact: bool,
    pub library_view: LibraryView,
    pub library_sort: LibrarySort,
    /// Orders of the pages of albums and of playlists in the Apple Music version, once chosen.
    pub album_order: Option<CardOrder>,
    pub playlist_order: Option<CardOrder>,
    /// The order of the discography of an artist there, by the day or by the name, and whether it shows
    /// only the covers.
    pub record_order: Option<CardOrder>,
    pub record_grid: bool,
    /// Parts of the sidebar of the Apple Music version that are folded, by their English titles.
    pub folded: Vec<String>,
    /// The order of its entries where that was changed, by the name of their part.
    pub side_order: HashMap<String, Vec<String>>,
    /// The entries that were hidden there, the last one at the end.
    pub side_hidden: Vec<SideHidden>,
    /// Where the columns of songs end in the Apple Music version, as shares of their room: those of a
    /// list, and those of an album. 0 is the usual place.
    pub song_columns: [[f32; 2]; 2],
    /// From before all versions had the same columns: which ones were hidden, in a list and on an album. The one
    /// behind the title, and the last. [`Desk::new`] turns it into `columns`.
    #[serde(skip_serializing)]
    pub song_hidden: [[bool; 2]; 2],
    /// Which columns of songs the listener wants, in a list and on an album.
    pub columns: [columns::Choice; 2],
    /// Width the listener gave the column of the artists in the Apple Music version. 0 is the usual one.
    pub artists_width: f32,
    /// Width the listener gave the library. 0 is the usual one.
    pub library_width: f32,
    /// Inner size of the main window in points, saved when it closes.
    #[serde(default)]
    pub window_size: Option<[f32; 2]>,
    /// Outer top-left of the main window in screen pixels, saved with its size.
    #[serde(default)]
    pub window_pos: Option<[i32; 2]>,
    /// From before every theme had settings of its own, like `plain`, `theme_background` and `glass`.
    /// [`themes::convert`] puts them there.
    #[serde(skip_serializing)]
    pub spotify_panel: bool,
    /// The sheet on the right that was open in the Apple Music version, which opens again at the next start.
    #[serde(default)]
    pub side_open: Option<Pane>,
    /// Width the listener gave the panel on the right. 0 is the usual one.
    pub side_width: f32,
    /// Steps larger or smaller than usual, for [`zoom`].
    pub zoom: i8,
    pub eco: bool,
    pub fps_limit: FpsLimit,
    /// The listener's own names of Connect devices, by their IDs.
    pub device_names: std::collections::BTreeMap<String, String>,
    /// Draws every frame in full, however busy the graphics card is.
    pub no_tune: bool,
    pub close_behavior: CloseBehavior,
    /// The system says which song plays while another window is in front.
    #[serde(default)]
    pub song_notes: bool,
    #[serde(skip_serializing)]
    pub plain: bool,
    pub output: Option<String>,
    /// The outputs that Rustify has for itself while it plays, with an empty one for that of the system.
    pub exclusive_outputs: std::collections::BTreeSet<String>,
    pub audio_quality: AudioQuality,
    pub download_quality: AudioQuality,
    pub quality_split: bool,
    /// Change it with [`Desk::set_artwork`].
    pub artwork: ArtworkQuality,
    #[serde(default)]
    pub language: Option<Language>,
    pub no_keys: bool,
    /// Keys the listener gave to actions, in the window and in others.
    pub shortcuts: shortcuts::Shortcuts,
    /// Shortcuts that work in other windows too.
    #[serde(default)]
    pub hotkeys: bool,
    /// Whether programs on this computer may control the player, and the port they use if it is not the usual one.
    #[serde(default)]
    pub control: bool,
    #[serde(default)]
    pub control_port: u16,
    pub no_connect: bool,
    /// Whether Jams can be begun and joined.
    #[serde(default)]
    pub jam: bool,
    /// The shuffle button only shuffles.
    pub no_smart_shuffle: bool,
    pub custom_css: bool,
    /// From before every theme was a part of the app: a style sheet that changed one.
    /// [`themes::convert`] takes it apart.
    #[serde(skip_serializing)]
    pub custom: Option<String>,
    /// What the listener changed about the shape of the themes, by the names in [`css::SIZES`].
    #[serde(default)]
    pub shapes: std::collections::BTreeMap<String, std::collections::BTreeMap<String, f32>>,
    /// The color theme chosen for each theme, by the name of the theme.
    #[serde(default)]
    pub theme_colors: std::collections::BTreeMap<String, String>,
    /// The color theme chosen before every theme kept its own. [`themes::convert`] moves it.
    #[serde(default, skip_serializing)]
    pub theme: Option<String>,
    #[serde(skip_serializing)]
    pub theme_background: bool,
    /// What the listener changed about each theme, by the names in [`appearance::settings_of`]. Ask
    /// [`Extras::theme_switch`] and the like, which know what is usual.
    pub theme_settings: std::collections::BTreeMap<String, std::collections::BTreeMap<String, serde_json::Value>>,
    /// Element color overrides of each theme, by the name of the theme.
    #[serde(default)]
    pub palettes: std::collections::BTreeMap<String, crate::css::ThemeColors>,
    /// Element color overrides before every theme kept its own. [`themes::convert`] moves them.
    #[serde(default, skip_serializing)]
    pub colors: crate::css::ThemeColors,
    #[serde(skip_serializing)]
    pub glass: Option<glass::GlassStyle>,
    /// The glass of each theme. [`Extras::glass`] is that of the one in use.
    pub glasses: std::collections::BTreeMap<String, glass::GlassStyle>,
    pub skip_dj_speech: bool,
    /// Shuffle is plain chance, and does not go by what was heard lately.
    pub plain_shuffle: bool,
    /// Who slips in songs, and how often.
    pub guests: wander::Choice,
    /// Genres that are left out of similar songs and radio.
    pub tuned_out: Vec<String>,
    /// Songs heard within this many days come last, or not at all. 0 for all of them.
    pub spare_days: u32,
    /// The kinds of songs that are passed over, as [`rustify_player::Kinds`], and whether also in the listener's
    /// own playlists.
    pub skip_kinds: u16,
    pub skip_own: bool,
    /// Artists that make their music with AI are left out, except for these.
    pub hide_ai: bool,
    #[serde(default)]
    pub ai_allowed: Vec<String>,
    /// What is heard is passed on to these.
    pub listenbrainz: bool,
    pub lastfm: bool,
    /// The records that were saved before they came out, for a word on that day.
    #[serde(default)]
    pub pre_saved: Vec<coming::Waiting>,
    /// How fast podcasts are played, where that is not the usual speed.
    pub pace: Option<f32>,
    /// How far podcasts were played here, by the address of the episode.
    #[serde(default)]
    pub heard: HashMap<String, shows::Heard>,
    /// Where playlists and albums were left, the last one first.
    pub places: Vec<places::Place>,
    /// Lists do not offer to go on where they were left.
    pub no_places: bool,
    /// Neither Alt nor a drag of the line of the time lets songs be heard.
    pub no_taste: bool,
    /// The line of the time is the waveform of the song.
    pub wave_bar: bool,
    /// Home has no shelves with what was played in earlier years, and with birthdays of albums.
    pub no_past: bool,
    /// What the listener wants to reach in a year.
    pub goals: crate::goals::Goals,
    /// Filters that were kept.
    #[serde(default, deserialize_with = "rules::known")]
    pub filters: Vec<focus::Saved>,
    /// Playlists that fill themselves.
    #[serde(default, deserialize_with = "rules::known")]
    pub smart: Vec<smart::Smart>,
    /// The listener's notes on single songs, by the address of the playlist.
    pub row_notes: HashMap<String, Vec<notes::Note>>,
    /// What DJ was asked for, by the address of the playlist that was made of it.
    pub prompts: HashMap<String, prompted::Prompted>,
    /// Nothing is recommended below the listener's playlists.
    pub no_suggestions: bool,
    /// A song that was paused for long goes on where it was, not from the start of its line.
    pub goes_on_exactly: bool,
    /// A song that is asked for does not wait for the next bar.
    pub skips_at_once: bool,
    /// The computer may go to sleep while music plays.
    pub may_sleep: bool,
    /// What moves with the music.
    pub beat: beat::Beat,
    /// The picture that fills the window.
    pub visual: visual::Choice,
    #[serde(default)]
    pub dj_access: Option<bool>,
    pub connect_id: String,
    #[serde(default = "normal_size")]
    pub lyric_size: usize,
    pub offset: i32,
    pub lyric_mode: LyricMode,
    /// Kana above kanji.
    #[serde(default)]
    pub no_furigana: bool,
    /// Japanese, Korean and Chinese in Latin letters below the words.
    #[serde(default)]
    pub lyric_latin: bool,
    /// What the lines say in the language of the app, below them.
    #[serde(default)]
    pub translate: bool,
    /// The lyrics are in a window over those of other programs too, and the pointer goes through it.
    pub desk_lyrics: bool,
    pub desk_lyrics_locked: bool,
    /// Steps larger or smaller than usual, and where the listener left that window.
    pub desk_lyrics_size: i8,
    pub desk_lyrics_place: Option<beside::Place>,
    /// The same for the window with the big player.
    pub own_player_place: Option<beside::Place>,
    /// A card over other windows says which song comes next, and where the listener put it.
    pub next_card: bool,
    pub next_card_place: Option<beside::Place>,
    /// The button in the taskbar fills as the song plays. Windows only.
    pub taskbar_progress: bool,
    /// From before there were modes. [`Desk::new`] turns it into one.
    #[serde(skip_serializing)]
    pub no_sweep: bool,
    /// Offline cache of search-history entities; listening history is separate.
    #[serde(default)]
    pub local_recent: Vec<RecentItem>,
    #[serde(default)]
    pub search_history_v2: bool,
    #[serde(default)]
    pub hidden_recent: Vec<String>,
    #[serde(default)]
    pub blocked_artists: Vec<String>,
    /// Where the listener wants to know about concerts. It leaves this computer only with the question for them.
    #[serde(default)]
    pub town: Option<rustify_core::concerts::Town>,
    /// A speaker in the network was played on once.
    pub cast_used: bool,
    pub eq_enabled: bool,
    #[serde(default = "flat_eq")]
    pub eq_gains: [f32; EQ_BANDS],
    pub eq_preset: usize,
    pub eq_pro: bool,
    pub eq_detail: [f32; 6],
    pub eq_preamp: Option<f32>,
    pub eq_no_spectrum: bool,
    #[serde(
        default,
        alias = "eq_underwater",
        deserialize_with = "crate::equalizer::deserialize_effect_index"
    )]
    pub eq_effect: u8,
    /// How much each ear hears of the other side, as an index.
    pub eq_crossfeed: u8,
    /// From -1, only the left side, to 1.
    pub eq_balance: f32,
    /// What makes up for the headphones on this output.
    pub eq_headphones: Option<headphones::Headphones>,
    /// With the output of the system: the device that these are on, and those on the devices it had before.
    pub eq_sink: Option<String>,
    pub eq_ears: HashMap<String, headphones::Headphones>,
    /// The music plays on another device than the one that was chosen.
    #[serde(skip)]
    pub eq_elsewhere: bool,
    pub eq_saved: Vec<(String, equalizer::Curve)>,
    pub eq_devices: HashMap<String, equalizer::Profile>,
    pub eq_name: Option<String>,
    #[serde(default)]
    pub playlist_sort: HashMap<String, PlaylistSortSetting>,
    /// Episode order picked per podcast. Missing means oldest first.
    #[serde(default)]
    pub show_sort: HashMap<String, EpisodeSort>,
    /// Playlists whose songs go over into each other, by URI.
    pub mixes: HashMap<String, mixer::Mix>,
    /// Mix for every song, whichever list it plays from.
    pub global_mix: mix_all::GlobalMix,
    /// Semitones songs are moved by. Change it with [`Desk::change_transpose`].
    pub transpose: rustify_player::Transpose,
    /// Where songs begin and end, where that is not at their own ends. Change it with [`Desk::set_mark`].
    pub marks: rustify_player::Marks,
    /// The line of the time shows nothing of where the listener goes back to and what he skips.
    pub no_traces: bool,
    /// Which silent parts of songs are left out.
    pub skip_quiet: rustify_player::SkipQuiet,
    /// How fast songs are played. Change it with [`Desk::change_paces`].
    pub paces: rustify_player::Paces,
    /// Songs are played as loud as they were made.
    pub no_normalize: bool,
    pub volume_level: VolumeLevel,
    /// Whether the new Mix effects and looping controls were opted into.
    #[serde(default)]
    pub mix_effects: bool,
    /// Local cover images (playlist URI -> file path inside the data dir).
    #[serde(default)]
    pub playlist_covers: HashMap<String, String>,
    /// Folder track downloads are saved to. `None` means the system Downloads folder.
    #[serde(default)]
    pub download_dir: Option<String>,
}
fn normal_size() -> usize {
    1
}
fn flat_eq() -> [f32; EQ_BANDS] {
    [0.0; EQ_BANDS]
}
pub const EQ_CUSTOM: usize = EQ_PRESETS.len();
pub const EQ_PRESETS: &[(&str, [f32; EQ_BANDS])] = &[
    ("Flat", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Acoustic", [4.0, 3.0, 1.0, 1.5, 2.5, 2.0]),
    ("Bass Booster", [5.0, 4.0, 3.0, 1.0, 0.0, 0.0]),
    ("Bass Reducer", [-3.0, -3.0, -1.0, 0.0, 0.0, 0.0]),
    ("Classical", [4.0, 3.0, 0.0, 0.0, 0.0, 3.0]),
    ("Dance", [5.0, 3.0, 0.0, 1.0, 3.0, 4.0]),
    ("Deep", [4.0, 2.0, 0.0, 1.0, 3.0, 2.0]),
    ("Electronic", [4.0, 2.0, 0.0, 0.0, 3.0, 5.0]),
    ("Hip-Hop", [5.0, 3.0, 0.0, 1.0, 2.0, 1.0]),
    ("Jazz", [3.0, 1.0, 0.0, 1.0, 2.0, 3.0]),
    ("Latin", [3.0, 0.0, 0.0, 1.0, 3.0, 4.0]),
    ("Loudness", [5.0, 3.0, 0.0, 0.0, 3.0, 4.0]),
    ("Lounge", [3.0, 0.0, 0.0, 0.0, 2.0, 3.0]),
    ("Piano", [3.0, 1.0, 0.0, 1.0, 2.0, 3.0]),
    ("Pop", [-1.0, -1.0, 2.0, 3.0, 2.0, 0.0]),
    ("R&B", [4.0, 2.0, 0.0, 1.0, 2.0, 1.0]),
    ("Rock", [4.0, 2.0, 0.0, 1.0, 3.0, 4.0]),
    ("Small Speakers", [4.0, 2.0, 0.0, -1.0, -2.0, -2.0]),
    ("Spoken Word", [-2.0, -1.0, 0.0, 2.0, 3.0, 1.0]),
    ("Treble Booster", [0.0, 0.0, 0.0, 1.0, 3.0, 5.0]),
    ("Treble Reducer", [0.0, 0.0, 0.0, -2.0, -3.0, -3.0]),
    ("Vocal Booster", [-1.0, -2.0, 0.0, 3.0, 3.0, 2.0]),
];
impl Extras {
    /// Rich Presence is on by default now that Rustify ships a built-in Discord
    /// application. Existing configs predate the marker and migrate once;
    /// turning the toggle off afterwards is preserved.
    /// Whether Rustify sends its own activity to Discord.
    pub fn own_presence(&self) -> bool {
        self.discord && self.discord_source == DiscordSource::Rustify
    }
    /// Spotify passes on what plays to Discord unless the session is private.
    pub fn private_session(&self) -> bool {
        !self.discord || self.discord_source == DiscordSource::Rustify
    }
    pub fn migrate_discord_default(&mut self) -> bool {
        if self.discord_migrated {
            return false;
        }
        self.discord_migrated = true;
        self.discord = true;
        true
    }
    /// Canvas is on by default in every theme. Existing configs predate the marker and
    /// migrate once; turning the switch off afterwards is preserved.
    pub fn migrate_canvas_default(&mut self) -> bool {
        if self.canvas_migrated {
            return false;
        }
        self.canvas_migrated = true;
        self.canvas = true;
        true
    }
    /// Keeps what was removed from the history out of it. The last 500 are remembered.
    pub fn hide_recent(&mut self, uris: Vec<String>) {
        self.hidden_recent.retain(|u| !uris.contains(u));
        self.hidden_recent.extend(uris);
        let over = self.hidden_recent.len().saturating_sub(500);
        self.hidden_recent.drain(..over);
    }
    /// How loud all songs are played.
    pub fn normalized(&self) -> Option<VolumeLevel> {
        (!self.no_normalize).then_some(self.volume_level)
    }
    pub fn toggle_mute(&mut self, current: f32) -> f32 {
        if current > 0.0 {
            self.last_volume = Some(current);
            0.0
        } else {
            self.last_volume.unwrap_or(0.8)
        }
    }

    pub fn remember(&mut self, q: &str) {
        if q.trim().is_empty() {
            return;
        }
        self.history.retain(|s| !s.eq_ignore_ascii_case(q));
        self.history.insert(0, q.into());
        self.history.truncate(10)
    }
}
pub type Pages = HashMap<Route, Arc<Page>>;
#[derive(Default)]
pub struct LikedSync {
    pub checked: Option<Instant>,
    pub in_flight: Option<u64>,
    pub focused: bool,
    pub requested: bool,
    pub failures: u32,
}
#[derive(Default)]
pub struct View {
    pub apple: apple::State,
    pub card_seq: u64,
    pub eq: equalizer::Editor,
    pub held: compare::Held,
    pub plan: String,
    pub market: String,
    pub edit_when_ready: Option<String>,
    pub membership: HashMap<String, bool>,
    /// What Spotify says of the listeners whose pages were open, by their names there.
    pub people: HashMap<String, Person>,
    /// Songs that recommendations are not made from, and whether a menu asked for them.
    pub ignored: HashSet<String>,
    pub ignored_asked: bool,
    pub moods: Moods,
    checking_membership: HashSet<String>,
    /// Counts the edits of lists, for what is made of their songs.
    pub edits: u64,
    pub liked_sync: LikedSync,
    pub radio_seq: u64,
    /// The radio of an artist or a song that was asked for: the playlist by what it is made from.
    pub radios: HashMap<String, String>,
    pub remote_ab: connect::RemoteAbRepeat,
    pub mini_requested: bool,
    pub mini_artwork: mini::MiniArtwork,
    pub mini_lyrics: mini::MiniLyricsCache,
    /// The song or list that was started last, and when. A double press does not pause it.
    pub recent_start: Option<(String, f64)>,
    pub past: Vec<Route>,
    pub forward: Vec<Route>,
    pub entered: f64,
    pub query: String,
    pub search_at: Option<f64>,
    pub focus_search: bool,
    /// Some text field has the keyboard, so letters are not shortcuts.
    pub editing: bool,
    /// The search field has it.
    pub searching: bool,
    /// Library filter, an index into `library::KINDS`. `None` shows everything.
    pub kind: Option<usize>,
    /// The library entry Tab lands on. Up and Down move it, so the list is one stop, not forty.
    pub shelf_row: usize,
    /// The filtered library, the whole one and the open folder, in order. Kept until something
    /// they depend on changes.
    pub found: [Option<library::Found>; 3],
    /// The search of the library alone: whether it is open, has the keyboard, and what it says.
    pub library_search: bool,
    pub library_typing: bool,
    pub library_focus: bool,
    pub library_query: String,
    /// Text filtering the settings rows.
    pub settings_query: String,
    /// The program wrote that, to lead to one of them.
    pub settings_led: bool,
    /// The icons of the app in the settings, once they were shown.
    pub app_icons: Option<[rust_glass::ImageId; 6]>,
    /// The button that the menu of sort orders and views grows from.
    pub library_sort: Rect,
    /// The list that played last, and since when which ones did. Spotify learns that later.
    /// When what is on an open page of the library had played last. It stays in its place there, and
    /// moves up with the next visit.
    pub library_plays: HashMap<Route, HashMap<String, String>>,
    pub library_last: String,
    pub library_played: HashMap<String, String>,
    /// The library shows covers only.
    pub rail: bool,
    /// The window is narrow enough to fold the library by itself, and the listener opened it.
    pub library_narrow: bool,
    pub library_open: bool,
    /// The window is too narrow for the library to open at all, as in a small tile.
    pub library_stuck: bool,
    /// Where the edge of the library was drawn, whether a dragged item hovers over it, and how far it is dragged.
    pub library_edge: Rect,
    pub library_drop_over: bool,
    /// What happens to dragged songs that are let go now, when an entry of the library takes them.
    pub song_drop: Option<(&'static str, Icon)>,
    /// Whether they are over a place that is small itself, so that what they are carried on has to be small too.
    pub drag_over_small: bool,
    /// Where the player has its button for the queue, and since when songs are held over it.
    pub queue_button: Rect,
    /// Where the button for the devices is, if the player shows it, and the card above it.
    pub devices_button: Rect,
    pub unplugged: unplugged::Unplugged,
    /// The program next to which the music stays loud since the last press.
    pub kept_loud: Option<String>,
    pub reasons: reasons::Reasons,
    pub queue_since: Option<f64>,
    /// The songs of the queue as they are drawn, by their place among all that come.
    pub queue_rows: Vec<(usize, Rect)>,
    pub queue_top: f32,
    /// When rows were last apart for something that is dragged between them.
    pub rows_part: f64,
    pub suggest: suggest::Suggest,
    pub note_gone: Option<notes::Gone>,
    pub prompts: prompted::Prompts,
    /// The gap between two rows that songs are held over, where it can tell how they would sound there.
    pub magnet: Option<magnet::Magnet>,
    /// The plate with what is dragged as it was drawn last, and what that would lie on where it was taken from.
    pub plate: Option<landing::Plate>,
    pub drag_home: Option<(u64, Rect)>,
    /// Where it goes now that it was let go, how far it is, and what took it and gives for a moment.
    pub goal: Option<landing::Goal>,
    pub landing: Option<landing::Landing>,
    pub gulp: Option<(String, rust_glass::animation::Spring)>,
    /// Where the player is, and the cover in it.
    pub player_bar: Rect,
    pub player_art: Rect,
    /// Whether the pointer is over the library while something is dragged, and since when it is.
    pub drag_in_library: bool,
    pub drag_since: Option<f64>,
    pub library_pull: f32,
    /// How wide it was when its edge was pressed.
    pub library_grabbed: f32,
    /// Lists and texts that were asked to show everything.
    pub opened: HashSet<String>,
    /// Home categories stay in place while the next one loads.
    pub chips: Vec<HomeChip>,
    /// The Home facet that is sliding out while another one slides in.
    pub home_prev: Option<HomeData>,
    pub home_dir: f32,
    pub home_at: f64,
    /// What the open list shows, and what fades out of it since `list_at`.
    pub list_look: Option<ListLook>,
    pub list_old: Option<ListLook>,
    pub list_at: f64,
    /// How much of the next rows is there, and how far below their place they are.
    pub rows_in: Option<(f32, f32)>,
    /// Glass that floats over the page: the player, the parts of the line above the page, and the
    /// editor of a transition.
    pub floating: [Rect; 5],
    /// The field that finds something in the page, and the bar for selected songs, which float over it too.
    pub afloat: [Rect; 2],
    /// How far the page is scrolled.
    pub page_scroll: f32,
    /// The queue as it is after a song was dragged, until the player says so too, and how long to wait.
    pub queue_moved: Option<(Arc<Vec<rustify_player::UpcomingItem>>, f64)>,
    /// The line of buttons in the head of a list, where the Spotify version puts its sort order.
    /// What the buttons in the head of a page leave of their line.
    pub head_actions: Rect,
    /// Where the order of the list and the buttons behind it end.
    pub order_end: f32,
    /// What the sidebar showed last, and what fades out of it since `pane_at`.
    pub pane_seen: Option<Pane>,
    pub pane_prev: Option<Pane>,
    pub pane_at: f64,
    /// The pointer is on the strip that opens the song, where the right edge is drawn, and how far a drag has pulled the panel.
    pub side_peek: bool,
    pub inspector_edge: Rect,
    pub side_pull: f32,
    /// 0 for the queue, 1 for what was played before.
    pub queue_tab: u8,
    /// The lines of its lyrics have more room.
    pub lyrics_card_open: bool,
    /// What is open on the right of the pages, and whether something else has taken their place since
    /// (the settings, the big player and so on). It is there again after that.
    pub pane_back: Option<Pane>,
    pub pane_away: bool,
    pub queue_tab_at: f64,
    /// Credits of the song in the sidebar, once they are there.
    pub side_credits: (String, Option<TrackCredits>),
    pub words: shows::Words,
    /// How far episodes were played by what Spotify said last, and whether to the end.
    pub told: HashMap<String, (u64, bool)>,
    /// What was playing when that was looked at last, see [`Desk::remember_heard`].
    pub hears: String,
    /// The artists of songs that were played before their pages were kept were asked for.
    pub played_known: bool,
    /// By song. `None` while they are worked out.
    pub readings: HashMap<String, Option<Arc<Vec<rustify_core::readings::LineReading>>>>,
    pub translator: translate::Translator,
    /// The song that went into the played ones last.
    pub played_last: String,
    /// The button the player menu grows from, and whether volume is in reach without it.
    pub more: Rect,
    pub more_has_volume: bool,
    pub signal: signal::Shown,
    pub headphones: headphones::Chooser,
    pub sing: sing::Sing,
    /// How far the record in the menu of the speed has turned.
    pub turned: f32,
    /// The song whose speed is changed for itself, also while that is the one of all songs.
    pub speed_alone: Option<String>,
    pub speed_from: speed::Opener,
    pub part: part::Part,
    pub worn: worn::Worn,
    pub lines: loops::Lines,
    pub away: distance::Away,
    pub key_menu: transpose::SongMenu,
    pub tempo_menu: transpose::SongMenu,
    /// The transport button the Mix popup opens from.
    pub mix_button: Rect,
    pub local_filter: String,
    pub meter: stats::Meter,
    pub facts: columns::Facts,
    pub stars: stars::Stars,
    pub focus: focus::State,
    pub smart: smart::State,
    pub here: places::Here,
    pub jump: jump::Jump,
    pub feel: beat::Feel,
    pub visual: visual::Visual,
    pub journey: journey::Journey,
    pub concerts: concerts::Concerts,
    pub jam: jam::Jam,
    pub wander: wander::State,
    pub tune: tune::State,
    pub stretch: stretch::Stretch,
    pub fresh: fresh::Record,
    /// Which songs the player passes over.
    pub skips: skips::Told,
    pub ai: ai_music::AiMusic,
    pub friends: friends::Friends,
    pub coming: coming::Coming,
    /// The queue that becomes a playlist.
    pub queue_saving: Option<queue::Saving>,
    /// What was cleared in it, while it goes out of sight.
    pub queue_gone: Option<queue::Gone>,
    /// Queues that played before this one.
    pub earlier: past::Earlier,
    pub line_start: line_start::LineStart,
    pub on_beat: on_beat::OnBeat,
    /// The number that takes back what was cleared in the queue last, and the context it belongs to.
    pub queue_cleared: Option<(u64, u64)>,
    pub stats: stats::Board,
    pub own: habits::Own,
    pub diary: diary::Diary,
    pub once: once::Once,
    pub taste: taste::Taste,
    pub wave: wave_bar::Wave,
    /// The field for it gets the keyboard in this frame.
    pub local_focus: bool,
    /// What the page of files shows: 0 is what lies on this computer, and 1 the downloads.
    pub files_tab: u8,
    pub pane: Pane,
    pub last_pane: Pane,
    /// The pane that was closed is gone in the next frame, without its motion.
    pub pane_at_once: bool,
    pub expanded: bool,
    pub seek: Option<f32>,
    pub menu: Option<menus::Menu>,
    pub menu_pos: Vec2,
    /// The button that the menu grows from, and is next to. Without one it does so at the pointer.
    pub menu_anchor: Option<Rect>,
    /// What the sharing menu of the system was asked for in this frame.
    pub share: Option<chrome::Share>,
    pub menu_time: f64,
    pub menu_focus: bool,
    pub menu_exit: Option<menus::MenuExit>,
    /// What the keyboard opened the menu from, which gets the focus back.
    pub menu_from: Option<Id>,
    pub submenu: Option<menus::Submenu>,
    pub submenu_pos: Vec2,
    pub submenu_anchor: Rect,
    pub submenu_time: f64,
    /// It flows back into its line.
    pub submenu_leaves: bool,
    /// The line of the menu it belongs to.
    pub submenu_from: Option<Id>,
    pub right_targets: Vec<(Rect, menus::Menu)>,
    /// How many of them belong to the page, and so lie under the player.
    pub page_targets: usize,
    pub create_add_track: Option<Arc<[Track]>>,
    /// What takes the last edits back, each with a number of its own.
    pub undos: Vec<(u64, changes::Change)>,
    /// The rows of the open list that are on their way to new places.
    pub glide: glide::Glide,
    /// The same for the queue and the library, and for each part of the sidebar of Music.
    pub queue_seats: glide::Seats,
    pub library_seats: glide::Seats,
    /// Those of its covers, by how wide they are meant to be.
    pub cover_seats: HashMap<u32, glide::Seats>,
    pub side_seats: HashMap<&'static str, glide::Seats>,
    /// How far the next line of that is from its place.
    pub side_off: Vec2,
    /// Songs that wait for the page of the playlist they go to, which tells whether it has them.
    pub adding: Option<repeats::Adding>,
    /// The folders of the library that opened for songs that are dragged.
    pub folders: folders::Folders,
    pub undo_number: u64,
    #[cfg(feature = "lab")]
    pub edits_are_saved: bool,
    /// An edit goes on being saved until the walk says what came of it.
    #[cfg(feature = "lab")]
    pub edits_go_on: bool,
    /// To be taken back once the edit that is being saved is there.
    pub undo_waits: Option<Option<u64>>,
    pub sleep: Option<SleepTimer>,
    pub sleep_finished: Option<u64>,
    pub credits: Option<credits::Modal>,
    pub cover_view: Option<cover_view::CoverView>,
    /// The relatives of songs that were asked for, and where their encyclopedia has them.
    pub origins: HashMap<String, origins::Known>,
    /// The recap that runs.
    pub reel: Option<reel::Reel>,
    pub logout: bool,
    pub proxy: proxy::Form,
    /// The proxy changed, so the session has to be built again.
    pub reconnect: bool,
    /// Settings asked for it. `Rustify::update` has the window and the timings it needs.
    pub copy_debug_info: bool,
    pub cache_bytes: Option<u64>,
    pub scanning: bool,
    pub rescan: bool,
    /// The settings could not be written the last time.
    pub unsaved: bool,
    pub error_serial: u64,
    pub notice_serial: u64,
    pub empty_next_serial: u64,
    pub finished: u64,
    pub saved_at: f64,
    pub snapshot_ready: bool,
    pub last_presence: Option<(String, i64)>,
    /// Whether Discord gets Rustify's own activity. The settings can be ahead of it, see
    /// `Desk::discord_changed`.
    pub own_presence: bool,
    pub discord_changed: Option<std::time::Instant>,
    pub discord_due: Option<std::time::Instant>,
    pub pending_play: Option<Route>,
    /// What was asked to play a moment ago, see [`session::Starts`].
    pub starts: Option<session::Starts>,
    pub restore: Option<Route>,
    pub started: bool,
    pub outputs: Option<Vec<(String, String)>>,
    /// Why an output is shared that was wanted alone, once it was said.
    pub refused: Option<rustify_player::Refusal>,
    /// The switch of exclusive mode scrolls with the outputs, as the panel has no room for both.
    pub exclusive_low: bool,
    pub cast: cast::Cast,
    pub fullscreen: bool,
    /// Whether the window has the whole screen already. It gets there after `fullscreen` was asked for.
    pub whole_screen: bool,
    pub screen: WholeScreen,
    /// The whole screen was opened together with the big player, and they close together.
    pub fullscreen_once: bool,
    /// For how many frames the big player has been where it belongs, open or closed.
    pub player_rests: u8,
    /// It gets there without a motion, once.
    pub player_at_once: bool,
    /// What `Desk::look` was made from.
    pub look_from: Option<(Skin, [Option<f32>; crate::css::SIZES.len()])>,
    pub media_tried: bool,
    /// The keys that other windows were asked for last, or `None` while they are off.
    pub hotkeys_for: Option<hotkeys::Keys>,
    pub media_error: bool,
    pub stage: stage::Stage,
    pub loading_done: Option<f64>,
    pub loading_out_from: f32,
    pub loading_since: Option<f64>,
    pub page_in_at: f64,
    /// The last page that was there, which the background goes by.
    pub wall_route: Option<Route>,
    pub cover_morph: Option<CoverMorph>,
    pub morph_back: Option<MorphBack>,
    pub flight: Option<Flight>,
    /// The action that waits for its new keys.
    pub recording: Option<shortcuts::Action>,
    pub hero_current: Option<(Route, Rect)>,
    /// The picture that flew to the head of a page, and until when. It stays there until the page
    /// has loaded its own, which may be another file.
    pub hero_stand: Option<(Route, ImageId, f64)>,
    pub rendering_old: bool,
    pub search_history_open: bool,
    /// Below the field of the Apple Music version while one types: what Spotify offered, whether it is
    /// seen, when to ask for more, and the line that the arrow keys went to.
    pub suggestions: rustify_core::catalog::Suggestions,
    pub suggest_open: bool,
    pub suggest_at: Option<f64>,
    pub suggest_pick: Option<usize>,
    pub search_rect: Rect,
    pub search_id: Option<Id>,
    pub history_searches: Vec<RecentItem>,
    pub history_loading: bool,
    pub history_at: f64,
    /// Kind of results the search page is narrowed to.
    pub search_kind: &'static str,
    pub search_filter: usize,
    /// The filter that was shown before, and when it was left.
    pub filter_swap: Option<(usize, f64)>,
    /// When the current UI language was picked, for the fade/slide swap.
    pub lang_at: f64,
    /// Scroll position of each search page and filter. The state of a scroll
    /// area is forgotten when it is not drawn for a while.
    pub search_scroll: HashMap<(Route, usize), Place>,
    /// Where the endless list of the search page drawn last starts on screen.
    pub search_list: Option<(ListKind, f32)>,
    pub search_loading: HashSet<(Route, SearchGroup)>,
    pub search_errors: HashMap<(Route, SearchGroup), &'static str>,
    pub transition: Transition,
    pub transition_at: f64,
    pub next_transition: Option<Transition>,
    pub side_index: usize,
    pub prev_route: Option<Route>,
    pub prev_page: Option<Arc<Page>>,
    pub artist_modal: Option<ArtistModal>,
    /// The window with previews of the songs of a page.
    pub feed: Option<feed::Feed>,
    pub artist_years: HashMap<String, Option<u32>>,
    pub bar_old: Option<Track>,
    /// The format label of the song sliding out in the player bar.
    pub bar_old_format: String,
    pub bar_since: f64,
    pub bar_sign: f32,
    /// Note under "Streaming quality": the current one, the one fading out, and when that swap began.
    pub stream_note: Option<(String, Option<&'static str>)>,
    pub stream_note_prev: Option<(String, Option<&'static str>)>,
    pub stream_note_at: f64,
    pub player_more: Option<Rect>,
    pub connect: connect::ConnectState,
    pub remote_tracks: HashMap<String, Track>,
    pub connect_fetching: HashSet<String>,
    pub connect_skipped: HashSet<String>,
    pub connect_retry: HashMap<String, f64>,
    pub connect_fetch_at: f64,
    pub connect_remote: String,
    pub connect_prefetched: String,
    pub connect_pending: Option<(String, f64)>,
    pub connect_volume: Option<RemoteVolume>,
    /// The last message about Spotify Connect, and when it was shown.
    pub connect_said: Option<(String, f64)>,
    pub connect_active: Option<connect::DeviceView>,
    pub renaming: Option<crate::device_names::Renaming>,
    pub connect_prev_active: Option<connect::DeviceView>,
    /// The devices that do not play, as they were seen last.
    pub connect_others: Vec<connect::DeviceView>,
    pub connect_switch_at: f64,
    /// Track export to a folder the listener can open in any player.
    pub export: Option<offline::ActiveExport>,
    pub export_queue: Vec<offline::ExportRequest>,
    pub export_seq: u64,
    pub pending_download_pick: Option<offline::ExportPick>,
    pub removing_download: bool,
    /// Track selection mode in the song table.
    pub selecting: bool,
    pub selection_uri: String,
    pub selected_tracks: HashSet<String>,
    pub selection_anchor: Option<usize>,
    /// The songs that the list on the page has for the queue, and the row that the keyboard is on, with its frame.
    pub to_queue: Vec<Track>,
    pub key_row: Option<(u64, Vec2)>,
    /// The listener looks at another window.
    pub behind: bool,
    pub beside: Box<beside::Beside>,
    /// What is drawn now is the big player in its own window, and not in the main one.
    pub apart: bool,
    /// The small player is on the screen, or the big one in a window of its own.
    pub mini_there: bool,
    /// The song that the listener knows of.
    pub song_told: String,
    pub backup: backup::Backup,
    pub clips: clips::Clips,
    pub keep: keep::Keep,
    pub sheet: Option<sheet::Sheet>,
    /// The playlist that the listener has just joined, until it is in the library.
    pub together_joined: Option<String>,
    pub tables: tables::Tables,
    /// The server for other programs.
    pub api: api::Api,
    /// What tells ListenBrainz and Last.fm about songs.
    pub scrobble: scrobble::Scrobbler,
    /// A song that is liked, or no longer, after the current edit, and the one whose like the system answers with a note.
    pub like_waits: Option<(Track, bool, bool)>,
    /// What the listener did while a playlist was kept up to date, to be saved after that.
    pub edits_wait: Vec<changes::Change>,
    /// What can take the place of songs that no longer play, as far as Spotify was asked.
    pub instead: HashMap<String, Option<Track>>,
    pub like_told: Option<Track>,
    /// The notes there would have been.
    #[cfg(feature = "lab")]
    pub notes: Vec<(String, String)>,
    /// What the list on the page was asked to do, and in which frame.
    pub rows_act: Option<(picking::RowsAct, u64)>,
    /// The edit that comes of it, for when the page is drawn: until then its rows are the ones from before.
    pub rows_change: Option<changes::Change>,
    /// The selected songs as the list said last, in the frame `picked_at`, and how much of their bar there is.
    pub picked: picking::Picked,
    pub picked_at: u64,
    pub picked_shown: f32,
    /// What the songs of the page were filtered by in the last frame, and which page that was.
    pub sieve: find::Sieve,
    pub sieve_on: Option<Route>,
    /// How far the page was scrolled before something was looked for in it.
    pub find_from: Option<f32>,
    /// Where the rows of the page began in the last frame.
    pub rows_top: f32,
}
impl View {
    pub fn begin_membership(&mut self, uri: &str) -> bool {
        !self.membership.contains_key(uri) && self.checking_membership.insert(uri.into())
    }

    pub fn finish_membership(&mut self, uri: String, saved: Option<bool>) {
        self.checking_membership.remove(&uri);
        if let Some(value) = saved {
            // A local edit of this item takes precedence over an earlier lookup.
            self.membership.entry(uri).or_insert(value);
        }
    }
}

#[test]
fn membership_checks_retry_and_respect_edits_to_the_same_item() {
    let mut v = View::default();
    assert!(v.begin_membership("a"));
    assert!(!v.begin_membership("a"));
    v.finish_membership("a".into(), None);
    assert!(!v.membership.contains_key("a"));
    assert!(v.begin_membership("a"));
    assert!(v.begin_membership("b"));
    v.membership.insert("b".into(), false);
    v.finish_membership("a".into(), Some(true));
    v.finish_membership("b".into(), Some(true));
    assert!(v.membership["a"]);
    assert!(!v.membership["b"]);
    assert!(!v.begin_membership("a"));
}

/// An endless list on the search page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ListKind {
    Tracks,
    /// Covers close to `wish` wide, `gap` apart.
    Cards { wish: f32, gap: f32 },
}
impl View {
    pub fn record_connect_track(&mut self, (uri, track): (String, Track)) {
        self.connect_retry.remove(&uri);
        if track.playable {
            self.remote_tracks.insert(uri, track);
        } else {
            self.connect_skipped.insert(uri);
        }
    }

    pub fn retry_missing_tracks(&mut self, requested: Vec<String>, now: f64) {
        self.connect_retry.retain(|_, until| *until > now);
        for uri in requested {
            if !self.remote_tracks.contains_key(&uri) && !self.connect_skipped.contains(&uri) {
                self.connect_retry.insert(uri, now + 60.);
            }
        }
    }

    pub fn connect_track_due(&self, uri: &str, now: f64) -> bool {
        !self.connect_skipped.contains(uri)
            && self.connect_retry.get(uri).is_none_or(|until| now >= *until)
    }
}

#[test]
fn only_failed_connect_lookups_are_retried() {
    let mut view = View::default();
    view.record_connect_track(("blocked".into(), Track { playable: false, ..Default::default() }));
    view.retry_missing_tracks(vec!["blocked".into(), "missing".into()], 5.);
    assert!(!view.connect_track_due("blocked", 100.));
    assert!(!view.connect_track_due("missing", 64.));
    assert!(view.connect_track_due("missing", 65.));
    let song = Track { title: "Unavailable track".into(), playable: true, ..Default::default() };
    view.record_connect_track(("missing".into(), song));
    assert!(view.remote_tracks.contains_key("missing"));
    assert!(view.connect_retry.is_empty());
}

impl ListKind {
    /// Items in a row and the height of a row, in a list this wide.
    pub fn rows(self, width: f32) -> (usize, f32) {
        match self {
            Self::Tracks => (1, 60.),
            Self::Cards { wish, gap } => {
                let (count, _, h) = tiles(width, wish, gap);
                (count, h + gap + 2.)
            }
        }
    }
}
/// Covers about `wish` wide with their names below, as many in a row as fit: their number, the
/// width of one, and its height with the name.
pub fn tiles(width: f32, wish: f32, gap: f32) -> (usize, f32, f32) {
    let count = ((width + gap) / (wish + gap)).round().max(2.) as usize;
    let size = (width + gap) / count as f32 - gap;
    (count, size, size + 46.)
}
/// A scroll position that stays at the same item when the width changes, and
/// with it the number of cards in a row.
#[derive(Clone, Copy, Debug, Default)]
pub struct Place {
    pub y: f32,
    /// The list, and where it starts in the content.
    list: Option<(ListKind, f32)>,
    width: f32,
    /// The item at the top, and how much of its row is scrolled away. There is
    /// none while the page is above the list.
    pub item: Option<usize>,
    part: f32,
}
impl Place {
    /// Takes over a position the reader scrolled to. The item stays the same
    /// if the position did, so going through several widths adds up to nothing.
    pub fn scrolled(&mut self, y: f32) {
        if (y - self.y).abs() <= 0.5 {
            return;
        }
        self.y = y;
        self.item = None;
        if let Some((kind, top)) = self.list.filter(|(_, top)| y > *top) {
            let (count, height) = kind.rows(self.width);
            let row = ((y - top) / height).round();
            self.item = Some(row as usize * count);
            self.part = (y - top) / height - row;
        }
    }
    /// Notes the layout of this frame. Returns `true` if the position moved.
    pub fn laid_out(&mut self, list: Option<(ListKind, f32)>, width: f32) -> bool {
        let same = self.width == width
            && match (self.list, list) {
                (Some((a, x)), Some((b, y))) => a == b && (x - y).abs() <= 1.,
                (a, b) => a == b,
            };
        if same {
            return false;
        }
        let old = self.y;
        let first = self.list.is_none();
        (self.list, self.width) = (list, width);
        if first {
            self.y = f32::NEG_INFINITY;
            self.scrolled(old);
        } else if let (Some(item), Some((kind, top))) = (self.item, list) {
            let (count, height) = kind.rows(width);
            self.y = (top + ((item / count) as f32 + self.part) * height).max(0.);
        }
        (self.y - old).abs() > 0.5
    }
    pub fn resized(&mut self, width: f32) -> bool {
        self.laid_out(self.list, width)
    }
}
#[derive(Clone)]
pub struct RemoteVolume {
    pub target: String,
    pub value: f32,
    pub changed_at: f64,
    /// What was sent last. The same value is not sent again.
    pub sent: Option<f32>,
}
pub enum SleepTimer {
    Minutes {
        until: std::time::Instant,
        minutes: u64,
    },
    EndOfTrack {
        uri: String,
    },
}

pub fn friendly(e: &str) -> &'static str {
    if e.starts_with("Transition preview") {
        tr("Transition preview unavailable")
    } else if e.contains("http status 429") {
        tr("Spotify rate limit reached. Wait a minute and try again.")
    } else if e.contains("http status 403") {
        tr("This track can’t be played on your account. It may be restricted by explicit-content settings, unavailable in your region, or require Premium.")
    } else if e.contains("http status 401")
        || e.contains("token refresh failed")
        || e.contains("no access token")
    {
        tr("Session expired. Sign in again from Settings.")
    } else if e.contains("http status 5") {
        tr("Spotify’s server has a problem right now. Try again later. Songs saved on this computer still play.")
    } else if e.contains("output") {
        tr("Check your audio output device and try again.")
    } else if e.contains("local file") {
        tr("File unavailable. Rescan your music folders.")
    } else if e.starts_with("Skipped track") {
        tr("Couldn’t play this track. Skipping to the next one.")
    } else {
        tr("Couldn’t load this item. Check your connection and try again.")
    }
}
/// Order of the places in the library column. Pages slide in from the side they are on.

pub fn parse_iso_seconds(s: &str) -> Option<i64> {
    Some(rustify_core::friends::parse_iso_ms(s)?.div_euclid(1000))
}

pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[test]
fn added_times_use_the_offset_and_calendar_date() {
    let utc = parse_iso_seconds("2026-01-01T10:00:00Z");
    assert_eq!(utc, Some(1767261600));
    assert_eq!(parse_iso_seconds("2026-01-01T12:00:00.250+02:00"), utc);
    assert_eq!(parse_iso_seconds("2026-01-01T06:30:00-03:30"), utc);
    assert_eq!(parse_iso_seconds("1969-12-31T23:59:59.500Z"), Some(-1));
    assert!(parse_iso_seconds("2024-02-29T00:00:00Z").is_some());
    assert!(parse_iso_seconds("2026-02-29T00:00:00Z").is_none());
    assert!(parse_iso_seconds("2026-04-31T00:00:00Z").is_none());
    assert!(parse_iso_seconds("2026-01-01T12:00:00+02:60").is_none());
}

pub fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    (y + i64::from(m <= 2), m, d)
}

fn ago_key(lang: Language, n: i64, unit: &str) -> String {
    match i18n::plural(lang, n.unsigned_abs()) {
        i18n::Plural::One => format!("{{count}} {unit} ago"),
        i18n::Plural::Few => format!("{{count}} {unit}s few ago"),
        i18n::Plural::Many if matches!(lang, Language::Russian | Language::Polish) => format!("{{count}} {unit}s many ago"),
        i18n::Plural::Many => format!("{{count}} {unit}s ago"),
    }
}

pub fn format_added_at(iso: &str) -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let Some(ts) = parse_iso_seconds(iso) else {
        return String::new();
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let diff = (now - ts).max(0);
    if diff < 60 {
        return tr("Just now").into();
    }
    let lang = i18n::current();
    let (n, unit) = if diff < 3_600 {
        (diff / 60, "minute")
    } else if diff < 86_400 {
        (diff / 3_600, "hour")
    } else if diff < 7 * 86_400 {
        (diff / 86_400, "day")
    } else if diff < 28 * 86_400 {
        (diff / (7 * 86_400), "week")
    } else {
        let (y, m, d) = civil_from_days(ts.div_euclid(86_400));
        if lang == Language::English {
            const MONTHS: [&str; 12] = [
                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
            ];
            return format!("{} {}, {}", MONTHS[(m - 1) as usize], d, y);
        }
        return i18n::format_date(Some(&y.to_string()), m as usize, d as usize);
    };
    tf(&ago_key(lang, n, unit), &[("count", &n.to_string())])
}
/// The same for the middle of a sentence.
pub fn added_at_within(iso: &str) -> String {
    within(i18n::current(), format_added_at(iso))
}
fn within(language: Language, text: String) -> String {
    // Of the English texts all others start with a number or a month.
    if language == Language::English && text != "Just now" {
        return text;
    }
    // Only the first letter: German writes the days and months in it large.
    let mut letters = text.chars();
    letters.next().map(|c| c.to_lowercase().chain(letters).collect()).unwrap_or_default()
}

pub fn sidebar_index(route: &Route) -> Option<usize> {
    match route {
        Route::Home(_) => Some(0),
        Route::Search(_) | Route::Genre(_) => Some(1),
        Route::Recents(_) => Some(2),
        Route::Stats => Some(3),
        Route::Files => Some(4),
        Route::Themes | Route::Theme(_) => Some(5),
        Route::Library(_) => Some(6),
        _ => None,
    }
}
/// Name of a list or track, with Spotify's built-in ones translated.
pub fn item_title<'a>(uri: &str, title: &'a str) -> &'a str {
    if matches!(uri, COLLECTION_TRACKS_URI | LIKED_SONGS_URI) {
        tr("Liked Songs")
    } else if matches!(title, "Your Episodes" | "Unavailable track" | "Unknown track") {
        tr(title)
    } else {
        title
    }
}
pub fn as_card(t: &Track) -> Card {
    Card {
        uri: t.uri.clone(),
        kind: EntityKind::Track,
        title: t.title.clone(),
        subtitle: t.artist_names.clone(),
        art: t.art.clone(),
        color: t.color,
        round: false,
        track: Some(t.clone()),
    }
}
pub fn recent_item_from_card(c: &Card) -> RecentItem {
    RecentItem {
        uri: c.uri.clone(),
        kind: c.kind,
        title: c.title.clone(),
        subtitle: strip_html(&c.subtitle),
        art: c.art.clone(),
        color: c.color,
        added_at: String::new(),
        artists: Vec::new(),
    }
}
pub fn recent_item_from_track(t: &Track) -> RecentItem {
    RecentItem {
        uri: t.uri.clone(),
        kind: if t.uri.starts_with("spotify:episode:") {
            EntityKind::Other
        } else {
            EntityKind::Track
        },
        title: t.title.clone(),
        subtitle: t.artist_names.clone(),
        art: t.art.clone(),
        color: t.color,
        added_at: String::new(),
        artists: t.artists.iter().filter(|a| a.uri.starts_with("spotify:artist:")).cloned().collect(),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_time_within_a_sentence_starts_small() {
        let of = |language, text: &str| within(language, text.to_owned());
        assert_eq!(of(Language::German, "Vor 3 Tagen"), "vor 3 Tagen");
        assert_eq!(of(Language::Bulgarian, "Преди 2 дни"), "преди 2 дни");
        assert_eq!(of(Language::English, "Just now"), "just now");
        assert_eq!(of(Language::English, "Jan 5, 2026"), "Jan 5, 2026");
        assert_eq!(of(Language::Turkish, ""), "");
    }
    #[test]
    fn a_place_stays_at_its_item_through_widths() {
        let cards = ListKind::Cards { wish: 168., gap: 18. };
        let (count, height) = cards.rows(1000.);
        assert!(count == 5 && (height - 251.6).abs() < 0.01, "as the page draws them: {count}, {height}");
        let list = Some((cards, 57.));
        let mut p = Place::default();
        p.scrolled(4000.);
        p.laid_out(list, 1076.);
        let (y, item) = (p.y, p.item.unwrap());
        assert!(y == 4000. && item > 0 && item % 6 == 0);
        // A drawer slides open and shut: every width on the way is drawn.
        for w in (500..=1076).rev().chain(500..=1076) {
            p.resized(w as f32);
            p.scrolled(p.y);
            p.laid_out(list, w as f32);
            let (count, height) = cards.rows(w as f32);
            let top = 57. + (item / count) as f32 * height;
            assert!((p.y - top).abs() <= height * 0.51, "width {w}");
            assert_eq!(p.item, Some(item));
        }
        assert!((p.y - y).abs() < 0.5);

        // Songs keep their row when the shelves above them grow.
        let mut p = Place::default();
        p.scrolled(3000.);
        p.laid_out(Some((ListKind::Tracks, 2000.)), 1076.);
        assert!(p.laid_out(Some((ListKind::Tracks, 2150.)), 900.));
        assert!((p.y - 3150.).abs() < 0.5);
    }

    #[test]
    fn mute_preserves_quiet_volume_across_restart() {
        let mut prefs: Extras = serde_json::from_str("{}").unwrap();
        assert_eq!(prefs.toggle_mute(0.0), 0.8);
        assert_eq!(prefs.toggle_mute(0.02), 0.0);
        let mut restored: Extras =
            serde_json::from_slice(&serde_json::to_vec(&prefs).unwrap()).unwrap();
        assert_eq!(restored.toggle_mute(0.0), 0.02);
    }
    #[test]
    fn equalizer_prefs_roundtrip_and_defaults() {
        let mut prefs = Extras::default();
        assert!(!prefs.eq_enabled);
        assert_eq!(prefs.eq_gains, [0.0; EQ_BANDS]);
        assert_eq!(prefs.eq_preset, 0);
        prefs.eq_enabled = true;
        prefs.eq_gains = EQ_PRESETS[2].1;
        prefs.eq_preset = 2;
        let restored: Extras =
            serde_json::from_slice(&serde_json::to_vec(&prefs).unwrap()).unwrap();
        assert!(restored.eq_enabled);
        assert_eq!(restored.eq_gains, prefs.eq_gains);
        assert_eq!(restored.eq_preset, 2);
        let legacy: Extras = serde_json::from_str("{\"history\":[]}").unwrap();
        assert!(!legacy.eq_enabled);
        assert_eq!(legacy.eq_gains, [0.0; EQ_BANDS]);
        assert_eq!(legacy.eq_preset, 0);
        for (name, gains) in EQ_PRESETS {
            assert!(
                gains.iter().all(|g| g.abs() <= EQ_MAX_DB),
                "preset {name} out of range"
            );
        }
    }
    #[test]
    fn discord_defaults_on_with_one_time_opt_out() {
        let mut fresh = Extras::default();
        assert!(!fresh.discord_migrated);
        assert!(fresh.migrate_discord_default());
        assert!(fresh.discord);
        assert!(!fresh.migrate_discord_default());
        fresh.discord = false;
        let mut restored: Extras =
            serde_json::from_slice(&serde_json::to_vec(&fresh).unwrap()).unwrap();
        assert!(!restored.migrate_discord_default());
        assert!(!restored.discord);
        let mut legacy: Extras = serde_json::from_str("{\"discord\":false}").unwrap();
        assert!(legacy.migrate_discord_default());
        assert!(legacy.discord);
    }
    #[test]
    fn canvas_defaults_on_with_one_time_opt_out() {
        let mut fresh = Extras::default();
        assert!(!fresh.canvas_migrated && !fresh.canvas);
        assert!(fresh.migrate_canvas_default());
        assert!(fresh.canvas);
        assert!(!fresh.migrate_canvas_default());
        fresh.canvas = false;
        let mut restored: Extras =
            serde_json::from_slice(&serde_json::to_vec(&fresh).unwrap()).unwrap();
        assert!(!restored.migrate_canvas_default());
        assert!(!restored.canvas);
        let mut legacy: Extras = serde_json::from_str("{\"canvas\":false}").unwrap();
        assert!(legacy.migrate_canvas_default());
        assert!(legacy.canvas);
    }
    #[test]
    fn discord_shows_one_activity_at_a_time() {
        let mut e: Extras = serde_json::from_str("{\"discord\":true}").unwrap();
        assert_eq!(e.discord_source, DiscordSource::Rustify);
        assert!(e.own_presence() && e.private_session());
        e.discord_source = DiscordSource::Spotify;
        let mut e: Extras = serde_json::from_slice(&serde_json::to_vec(&e).unwrap()).unwrap();
        assert!(!e.own_presence() && !e.private_session());
        e.discord = false;
        assert!(!e.own_presence() && e.private_session());
    }
    #[test]
    fn links() {
        assert_eq!(
            Route::link("https://open.spotify.com/intl-de/album/abcdef?si=x"),
            Some(Route::item("spotify:album:abcdef"))
        );
        assert_eq!(
            Route::link("spotify:playlist:37i9dQZF1F5p3rmiWPIYgZ"),
            Some(Route::item(LIKED))
        );
        assert_eq!(Route::link("other:track:abc"), None);
        // Search and Browse name one page in two ways.
        let genre = Some(Route::Genre("spotify:page:0JQ5DAqbMKFC7do0jUgBzi".into()));
        for link in ["spotify:genre:0JQ5DAqbMKFC7do0jUgBzi", "spotify:page:0JQ5DAqbMKFC7do0jUgBzi", "https://open.spotify.com/genre/0JQ5DAqbMKFC7do0jUgBzi?si=x"] {
            assert_eq!(Route::link(link), genre, "{link}");
        }
        let person = |name: &str| Some(Route::User(format!("spotify:user:{name}")));
        assert_eq!(Route::link("https://open.spotify.com/user/electropos%C3%A9?si=x"), person("electroposé"));
        assert_eq!(Route::link("spotify:user:electroposé"), person("electroposé"));
        assert_eq!(Route::link("spotify:user:some.one_1"), person("some.one_1"));
        for bad in ["spotify:user:", "spotify:user:a%2Fb", "spotify:user:a%4", "spotify:user:a%FF"] {
            assert_eq!(Route::link(bad), None, "{bad}");
        }
        assert_eq!(
            Route::link("spotify:user:a:folder:b"),
            Some(Route::Library("spotify:user:a:folder:b".into()))
        );
        assert_eq!(Route::link("spotify:user:a:playlist:b"), Some(Route::item("spotify:playlist:b")));
        assert_eq!(Route::link("https://open.spotify.com/user/a/playlist/b"), Some(Route::item("spotify:playlist:b")));
        assert_eq!(Route::link("spotify:user:a:collection"), Some(Route::item(LIKED)));
        assert_eq!(Route::link("https://open.spotify.com/collection/tracks"), Some(Route::item(LIKED)));
        assert_eq!(Route::link("https://open.spotify.com/user/a"), Some(Route::User("spotify:user:a".into())));
        assert_eq!(Route::link("https://open.spotify.com/embed/track/b"), Some(Route::item("spotify:track:b")));
        assert_eq!(Route::link("https://open.spotify.com/artist/a/related"), Some(Route::Shelf("spotify:artist:a".into(), ArtistShelf::Related)));
    }
    #[test]
    fn genres_have_two_addresses() {
        let page = Some(Route::Genre("spotify:page:0JQ5DAqbMKFEC4WFtoNRpw".into()));
        for link in ["spotify:page:0JQ5DAqbMKFEC4WFtoNRpw", "spotify:genre:0JQ5DAqbMKFEC4WFtoNRpw", "https://open.spotify.com/genre/0JQ5DAqbMKFEC4WFtoNRpw"] {
            assert_eq!(Route::link(link), page, "{link}")
        }
        assert_eq!(Route::link("spotify:genre:rock"), Some(Route::Genre("spotify:genre:rock".into())));
        assert_eq!(Route::link("https://open.spotify.com/genre/section0JQ5DAqbMKFEC4WFtoNRpw"), Some(Route::Genre("spotify:section:0JQ5DAqbMKFEC4WFtoNRpw".into())));
        assert_eq!(Route::link("https://open.spotify.com/section/0JQ5"), Some(Route::Section("spotify:section:0JQ5".into())));
        let shelf = |uri: &str, recent| HomeSection { uri: uri.into(), recent, ..Default::default() };
        assert_eq!(Route::whole(&shelf("spotify:section:a", true)), Some(Route::Recents(0)));
        assert_eq!(Route::whole(&shelf("spotify:section:a", false)), Some(Route::Section("spotify:section:a".into())));
        assert_eq!(Route::whole(&shelf("", false)), None);
        assert_eq!(Route::link("https://open.spotify.com/author/a"), Some(Route::Author("spotify:author:a".into())));
    }
    #[test]
    fn what_was_removed_last_stays_out_of_the_history() {
        let mut extras = Extras::default();
        extras.hide_recent((0..500).map(|n| n.to_string()).collect());
        extras.hide_recent(vec!["7".into(), "new".into()]);
        assert_eq!(extras.hidden_recent.len(), 500);
        assert_eq!(extras.hidden_recent[498..], ["7", "new"]);
        assert_eq!(extras.hidden_recent[0], "1", "the oldest goes");
    }
    #[test]
    fn frame_rate_limit_defaults_to_adaptive() {
        let extras: Extras = serde_json::from_str("{}").unwrap();
        assert_eq!(extras.fps_limit, FpsLimit::Adaptive);
        assert_eq!(extras.close_behavior, CloseBehavior::MinimizeToTray);
        assert_eq!(extras.audio_quality, AudioQuality::Auto);
        assert_eq!(extras.artwork, ArtworkQuality::Default);
        assert_eq!(extras.language, None);
        assert!(!extras.custom_css);
        assert_eq!(
            FpsLimit::Fps60.interval(),
            Some(std::time::Duration::from_micros(16_666))
        );
        assert_eq!(
            FpsLimit::Fps90.interval(),
            Some(std::time::Duration::from_micros(11_111))
        );
        assert_eq!(FpsLimit::Adaptive.interval(), None);
    }
    #[test]
    fn podcast_order_defaults_to_oldest_and_persists_per_show() {
        let extras: Extras = serde_json::from_str(r#"{"show_sort":{"spotify:show:x":"newest"}}"#).unwrap();
        assert_eq!(extras.show_sort.get("spotify:show:x"), Some(&EpisodeSort::Newest));
        let None = extras.show_sort.get("spotify:show:other") else { panic!("unexpected order") };
        assert_eq!(EpisodeSort::default(), EpisodeSort::Oldest);
        assert_eq!(EpisodeSort::ALL.map(EpisodeSort::label), ["Oldest first", "Newest first"]);
    }
    #[test]
    fn history() {
        let mut x = Extras::default();
        for n in 0..15 {
            x.remember(&n.to_string())
        }
        x.remember("12");
        assert_eq!(x.history.len(), 10);
        assert_eq!(x.history[0], "12");
    }
}
/// What can be done with another listener.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Person {
    /// Whether what they play is hidden, where that can be changed.
    pub hidden: Option<bool>,
    pub blocked: bool,
    /// Spotify answered both. If not, it is asked again on the next visit.
    pub known: bool,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PersonChange {
    Hide(bool),
    Block(bool),
}
