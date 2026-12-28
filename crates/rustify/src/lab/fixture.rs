//! An offline catalog: invented artists, plus data that is broken on purpose.
//!
//! Active only while `RUSTIFY_FIXTURE` names a folder with `art/*.jpg` in it, so a `lab`
//! build without the variable still talks to Spotify. Paste one of the `BAD_*` links into
//! search to open a failing, endless, empty, malformed or very long page.
use super::*;
use rustify_core::concerts::{Concert, ConcertPage, Events, Offer, Tour, Town};

pub const BAD_OFFLINE: &str = "spotify:album:offline";
pub const BAD_ENDLESS: &str = "spotify:album:endless";
pub const BAD_EMPTY: &str = "spotify:playlist:empty";
pub const BAD_FIELDS: &str = "spotify:album:broken";
pub const BAD_HUGE: &str = "spotify:playlist:huge";
/// A page of the catalog shows up after this long, so loading states can be seen.
pub const LATENCY: Duration = Duration::from_millis(320);
const LONG: &str = "The Unreasonably Long Name of an Interlude That Became the Closing Track (Live at the Old Observatory, 2025 Remaster)";

/// Id, name, portrait, monthly listeners.
const ARTISTS: &[(&str, &str, &str, u64)] = &[
    ("vera", "Vera Lund", "p_vera", 4_218_604),
    ("ferry", "Night Ferry", "ferry", 911_020),
    ("oda", "Ода", "p_ode", 386_114),
    ("harbor", "Pale Harbor", "p_teo", 152_877),
    ("mikro", "Mikro Sonata", "p_kess", 64_310),
    ("quiet", "Тихий час", "p_mint", 1_204_551),
    ("juno", "Juno Vale", "p_juno", 9_840_233),
    ("teo", "Teo Marsh", "p_teo", 730_412),
    ("rain", "雨宿り", "rain", 88_401),
    ("loop", "Loop Collective", "lime", 2_013_998),
];
type Record = (&'static str, &'static str, &'static str, u32, &'static str, &'static [&'static str]);
/// Id (also the cover), title, artist id, color, year, tracks.
const ALBUMS: &[Record] = &[
    ("water", "Long Way Down to Water", "vera", 0xb06a4e, "2026", &["Low Sun", "Long Way Down to Water", "Harbour Glass", "Salt on the Door", "Everything We Kept", "Tidal Year", "Slow Machines", "A Room Facing East", "Undertow", "Evening, Finally"]),
    ("ferry", "Last Crossing", "ferry", 0x1b5a63, "2025", &["Deck Lights", "Cabin 412", "Fog Signal", "The Other Shore", "Engines Below", "Passengers", "Return Ticket", LONG]),
    ("oda", "Ода", "oda", 0xc2352b, "2026", &["Громче", "Ключи под ковриком", "Двор", "Никому не говори", "Пока не рассвело", "Последняя электричка", "Север", "Ода"]),
    ("harbor", "Contour Lines", "harbor", 0x8b8a86, "2024", &["Isobar", "Paper Coast", "Elevation", "Soft Edges", "Blue Ink", "Survey"]),
    ("mikro", "Études for Small Rooms", "mikro", 0x7f6a3c, "2023", &["Étude for Kettle and Window", "Étude for Two Chairs", "Radiator", "Stairwell, 4 a.m.", "Étude for a Door Left Open"]),
    ("quiet", "Тихий час", "quiet", 0xb7768a, "2025", &["Комната", "Плед", "Половина шестого", "Не звони", "Сонный трамвай", "Тише воды"]),
    ("arcade", "Glass Arcade", "juno", 0x5c4bb8, "2026", &["Coin Slot", "Glass Arcade", "Second Player", "High Score", "Continue?", "Attract Mode", "Insert Name"]),
    ("towers", "Violet Towers", "juno", 0x55309c, "2024", &["Lift", "Violet Towers", "Nobody on the Roof", "Antenna", "Late Checkout"]),
    ("hills", "Ochre", "teo", 0xb8702f, "2025", &["Dry Season", "Gravel", "Ochre", "Water Tower", "Two Dogs", "Porch Light"]),
    ("rain", "雨宿り", "rain", 0x2a3478, "2022", &["雨宿り", "傘の下", "窓", "三月の駅", "さよなら信号"]),
    ("lime", "LOOP 04", "loop", 0x9aad2a, "2026", &["Loop A", "Loop B", "Loop C (Extended)", "Locked Groove"]),
    ("ember", "Ember, Ember", "vera", 0x8c1220, "2023", &["Match", "Ember, Ember", "Red Room", "Smoke Signals", "Ash Wednesday"]),
];
/// The radio of everybody.
pub const RADIO: &str = "spotify:playlist:m_late";
/// Id (also the cover), title, owner, description.
const PLAYLISTS: &[(&str, &str, &str, &str)] = &[
    ("m_road", "Дорога домой", "You", "Электричка, наушники, последний свет за окном."),
    ("m_rain", "Rain on the window", "Spotify", "Slow guitars, soft drums and nowhere to be. Cover: Amayadori. The first half is for the walk home, the second for the kitchen with the lamp on, and the last three songs are for whoever is still awake. New ones come in every Friday, and the old ones leave without saying anything."),
    ("m_kitchen", "Kitchen radio", "You", ""),
    ("m_gym", "No skips, no drops", "Loop Collective", "Forty minutes at 132 BPM."),
    ("m_late", "Past midnight", "Spotify", "For when the building has gone quiet."),
];
const LYRICS: &[&str] = &[
    "The kettle clicks, the windows shine", "I leave the hallway light behind", "The road is thin, the hour is late",
    "The river doesn't mind the wait", "", "It's a long way down to water", "A long way down to you",
    "I count the steps, I lose the number", "And start again from two", "", "Your coat still hangs behind the door",
    "The salt has drawn a map on the floor", "I fold it small and take it along", "In case the tide has got it wrong", "",
    "It's a long way down to water", "A long way down to you", "And every lamp along the harbour", "Is burning halfway through",
    "", "So leave the gate, I know the way", "I've walked it every night this year",
];

/// The same in Spanish.
const MEANING: &[&str] = &[
    "Suena la tetera, brillan las ventanas", "Dejo atrás la luz del pasillo", "El camino es estrecho, la hora es tardía",
    "Al río no le importa la espera", "", "Hay un largo camino hasta el agua", "Un largo camino hasta ti",
    "Cuento los pasos, pierdo la cuenta", "Y vuelvo a empezar desde dos", "", "Tu abrigo aún cuelga tras la puerta",
    "La sal ha dibujado un mapa en el suelo", "Lo doblo y me lo llevo conmigo", "Por si la marea se ha equivocado", "",
    "Hay un largo camino hasta el agua", "Un largo camino hasta ti", "Y cada farol a lo largo del puerto", "Arde a media luz",
    "", "Así que deja la verja, conozco el camino", "Lo he andado cada noche este año",
];
pub fn meaning(lines: &[String]) -> Vec<String> {
    lines.iter().map(|l| LYRICS.iter().position(|w| w == l).map_or(String::new(), |n| MEANING[n].into())).collect()
}

fn dir() -> Option<PathBuf> {
    std::env::var_os("RUSTIFY_FIXTURE").map(PathBuf::from)
}
pub fn active() -> bool {
    dir().is_some()
}
/// Bytes of a cover named by a `fixture:` url. `None` leaves the url to the network.
pub fn image(url: &str) -> Option<Vec<u8>> {
    std::fs::read(dir()?.join("art").join(url.strip_prefix("fixture:")?)).ok()
}
fn art(name: &str) -> ImageSet {
    let url = format!("fixture:{name}.jpg");
    ImageSet { sources: vec![ImageSource { url, width: Some(640), height: Some(640) }] }
}
fn artist_ref(id: &str) -> ArtistRef {
    let name = ARTISTS.iter().find(|a| a.0 == id).map_or("", |a| a.1);
    ArtistRef { uri: format!("spotify:artist:{id}"), name: name.into() }
}
fn album_tracks(a: &Record) -> Vec<Track> {
    let by = artist_ref(a.2);
    a.5.iter()
        .enumerate()
        .map(|(i, title)| {
            // A fixed scramble keeps durations and play counts varied but identical on every run.
            let n = a.0.bytes().map(u64::from).sum::<u64>() * 7919 + i as u64 * 104_729;
            let mut artists = vec![by.clone()];
            if i % 5 == 3 {
                artists.push(artist_ref(ARTISTS[(n % 10) as usize].0));
            }
            artists.dedup();
            Track {
                uri: format!("spotify:track:{}{i}", a.0),
                title: title.to_string(),
                artist_names: artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", "),
                artists,
                album: Some(AlbumRef { uri: format!("spotify:album:{}", a.0), name: a.1.into() }),
                duration_ms: 131_000 + n % 190_000,
                art: art(a.0),
                color: Some(a.3),
                playable: true,
                explicit: i == 2,
                track_number: i as u32 + 1,
                // One album has a second disc.
                disc_number: if a.0 == "ferry" && i > 3 { 2 } else { 1 },
                playcount: Some(48_000 + n * 131 % 31_000_000),
                ..Default::default()
            }
        })
        .collect()
}
pub fn all_tracks() -> Vec<Track> {
    ALBUMS.iter().flat_map(album_tracks).collect()
}
/// Every `step`-th track, so each playlist mixes albums in its own order.
fn mix(step: usize, len: usize) -> Vec<Track> {
    let all = all_tracks();
    (0..len).map(|i| all[(i * step + step) % all.len()].clone()).collect()
}
fn card(uri: String, kind: EntityKind, title: &str, subtitle: &str, cover: &str) -> Card {
    Card { uri, kind, title: title.into(), subtitle: subtitle.into(), art: art(cover), color: None, round: kind == EntityKind::Artist, track: None }
}
fn album_card(a: &Record) -> Card {
    card(format!("spotify:album:{}", a.0), EntityKind::Album, a.1, &artist_ref(a.2).name, a.0)
}
fn artist_card(a: &(&str, &str, &str, u64)) -> Card {
    card(format!("spotify:artist:{}", a.0), EntityKind::Artist, a.1, "Artist", a.2)
}
fn list_card(p: &(&str, &str, &str, &str)) -> Card {
    card(format!("spotify:playlist:{}", p.0), EntityKind::Playlist, p.1, if p.2 == "You" { "Playlist" } else { p.2 }, p.0)
}
fn show_card(id: &str, name: &str, by: &str) -> Card {
    card(format!("spotify:show:{id}"), EntityKind::Other, name, by, id)
}
fn home(facet: &str) -> HomeData {
    let chips = [("", "All"), ("music-chip", "Music"), ("podcasts-chip", "Podcasts"), ("audiobooks-chip", "Audiobooks")]
        .map(|(id, label)| HomeChip { id: id.into(), label: label.into() })
        .to_vec();
    let section = |title: &str, cards: Vec<Card>| HomeSection { title: title.into(), uri: format!("spotify:section:{}", title.to_lowercase().replace(' ', "-")), total: cards.len(), cards, ..Default::default() };
    let shows = vec![show_card("pod_city", "Город говорит", "Студия на Лесной"), show_card("pod_slow", "Медленно", "Анна Рейн"), show_card("book", "The Lighthouse Inventory", "Read by Tom Ashe")];
    let sections = match facet {
        "podcasts-chip" => vec![section("Your shows", shows)],
        "audiobooks-chip" => Vec::new(),
        WHATS_NEW => vec![section("", ALBUMS.iter().filter(|a| a.4 == "2026").map(|a| Card { subtitle: format!("{} · December 25", album_card(a).subtitle), ..album_card(a) }).collect())],
        _ => vec![
            section("", vec![
                Card { art: ImageSet::default(), ..card(LIKED.into(), EntityKind::Playlist, "Liked Songs", "64 songs", "") },
                list_card(&PLAYLISTS[0]), album_card(&ALBUMS[0]), artist_card(&ARTISTS[6]), list_card(&PLAYLISTS[1]),
                shows[0].clone(), album_card(&ALBUMS[1]), list_card(&PLAYLISTS[2]),
            ]),
            section("Made for you", (0..7).map(|i| {
                let cover = ["m_late", "m_road", "p_juno", "m_kitchen", "badge", "m_gym", "p_vera"][i];
                card(format!("spotify:playlist:mix{i}"), EntityKind::Playlist, &format!("Daily Mix {}", i + 1), "Vera Lund, Ода, Juno Vale and more", cover)
            }).collect()),
            section("Jump back in", ALBUMS.iter().rev().map(album_card).collect()),
            // Where Spotify has it, which is how the page of new music finds it.
            HomeSection { uri: "spotify:section:0JQ5DAnM3wGh0gz1MXnukB".into(), ..section("New releases for you", ALBUMS.iter().filter(|a| a.4 == "2026").map(album_card).collect()) },
            section("Your favorite artists", ARTISTS.iter().map(artist_card).collect()),
            section("Shows to try", shows),
        ],
    };
    HomeData { greeting: "Good evening".into(), chips, sections, makers: makers() }
}
fn library() -> LibraryV3 {
    let item = |uri: String, kind, name: &str, subtitle: &str, cover: &str, pinned| LibraryItem { uri, kind, name: name.into(), subtitle: subtitle.into(), art: if cover.is_empty() { ImageSet::default() } else { art(cover) }, pinned, ..Default::default() };
    let mut items = vec![
        item(LIKED_SONGS_URI.into(), LibraryKind::LikedSongs, "Liked Songs", "64 songs", "", true),
        item("spotify:your-episodes".into(), LibraryKind::YourEpisodes, "Your Episodes", "3 new", "pod_city", true),
        item("spotify:user:mira:folder:trips".into(), LibraryKind::Folder, "Поездки", "4 playlists", "", false),
    ];
    for p in PLAYLISTS {
        items.push(item(format!("spotify:playlist:{}", p.0), LibraryKind::Playlist, p.1, p.2, p.0, p.0 == "m_road"));
    }
    for (album, artist) in ALBUMS.iter().zip(ARTISTS) {
        items.push(LibraryItem { year: album.4.parse().ok(), ..item(format!("spotify:album:{}", album.0), LibraryKind::Album, album.1, &artist_ref(album.2).name, album.0, false) });
        items.push(item(format!("spotify:artist:{}", artist.0), LibraryKind::Artist, artist.1, "", artist.2, false));
    }
    items.push(item("spotify:show:pod_slow".into(), LibraryKind::Show, "Медленно", "Анна Рейн", "pod_slow", false));
    items.push(item("spotify:show:book".into(), LibraryKind::Audiobook, "The Lighthouse Inventory", "Tom Ashe", "book", false));
    items.push(item(BAD_EMPTY.into(), LibraryKind::Playlist, "Новый плейлист", "You", "", false));
    // Played in the order they stand in and saved in another. Folders and what is pinned have no dates.
    for (n, i) in items.iter_mut().enumerate().filter(|(_, i)| !i.pinned && i.kind != LibraryKind::Folder) {
        i.played_at = format!("2026-{:02}-{:02}T19:00:00Z", 11 - n / 28, 28 - n % 28);
        i.added_at = format!("2025-{:02}-11T08:00:00Z", 1 + n * 5 % 12);
    }
    LibraryV3 { total_count: items.len() as u64, items }
}
/// Where the previews of a page are.
fn feed(kind: &str, id: &str) -> Option<rustify_core::feed::FeedLink> {
    Some(rustify_core::feed::FeedLink { uri: format!("spotify:watch-feed:{kind}:{id}"), art: ImageSet::default() })
}
/// Six songs at first and three more behind them. Every second one has a picture of a video.
pub fn previews(offset: u64) -> (Vec<rustify_core::feed::Preview>, Option<u64>) {
    let all = all_tracks().into_iter().step_by(3).enumerate().map(|(n, track)| {
        let face = track.artists.first().and_then(|a| ARTISTS.iter().find(|f| a.uri.ends_with(f.0)));
        rustify_core::feed::Preview {
            audio: Some(format!("fixture:{n}")),
            canvas: None,
            tags: ["shoegaze", "alternative rock", "dreamo"][n % 4..].iter().map(|t| rustify_core::feed::FeedTag { title: t.to_string(), uri: format!("spotify:watch-feed:discovery-feed:{t}") }).collect(),
            still: if n % 2 == 1 { track.art.clone() } else { ImageSet::default() },
            lead: face.map(|f| rustify_core::feed::FeedArtist { artist: artist_ref(f.0), art: art(f.2), listeners: Some(f.3) }),
            track,
        }
    });
    if offset == 0 { (all.take(6).collect(), Some(6)) } else { (all.skip(6).take(3).collect(), None) }
}
/// Notes that go up and down for half a minute, as the preview of a song. Those of one album have none.
pub fn taste(uri: &str) -> Option<Vec<u8>> {
    if uri.contains("ferry") {
        return None;
    }
    let (rate, len) = (22_050u32, 22_050 * 30u32);
    let mut wav = [b"RIFF".as_slice(), &(len * 2 + 36).to_le_bytes(), b"WAVEfmt \x10\0\0\0\x01\0\x01\0"].concat();
    wav.extend([rate, rate * 2].map(u32::to_le_bytes).concat());
    wav.extend_from_slice(b"\x02\0\x10\0data");
    wav.extend((len * 2).to_le_bytes());
    wav.extend((0..len).flat_map(|n| {
        let t = n as f32 / rate as f32;
        let x = (-(t % 0.5) * 6.).exp() * ((t * 80. * std::f32::consts::TAU).sin() + 0.4 * (t * 700. * std::f32::consts::TAU).sin());
        ((x * 18_000.) as i16).to_le_bytes()
    }));
    Some(wav)
}
/// Silence, as the sound of a preview.
pub fn sound() -> Option<Vec<u8>> {
    std::fs::read(dir()?.join("silence.ogg")).ok()
}
fn list(uri: &str, title: &str, owner: &str, description: &str, cover: Option<&str>, tracks: Vec<Track>) -> Page {
    let people = people(uri).unwrap_or_default();
    let member = |p: &rustify_core::sharing::Person| rustify_core::catalog::PlaylistMember { name: if p.owner { "You".into() } else { p.name.clone() }, username: p.username.clone() };
    Page::List(PlaylistPage {
        // Everybody of them put in some of the songs.
        added_by: (0..if people.is_empty() { 0 } else { tracks.len() }).map(|n| member(&people[n * 5 / 3 % people.len()])).collect(),
        members: people.iter().map(member).collect(),
        uri: uri.into(),
        title: title.into(),
        owner: owner.into(),
        owner_id: owner.to_lowercase(),
        description: description.into(),
        art: cover.map(art).unwrap_or_default(),
        color: tracks.first().and_then(|t| t.color),
        uids: (0..tracks.len()).map(|i| format!("uid{i}")).collect(),
        total_tracks: tracks.len() as u64,
        total_ms: tracks.iter().map(|t| t.duration_ms).sum(),
        tracks,
        feed: if owner == "You" { None } else { feed("playlist", uri) },
        made_for: if owner == "Spotify" { "Mira".into() } else { String::new() },
        public: Some(true),
        people,
    })
}
fn album(id: &str) -> Option<Page> {
    let a = ALBUMS.iter().find(|a| a.0 == id)?;
    let tracks = album_tracks(a);
    let by = artist_ref(a.2);
    Some(Page::Album(AlbumPage {
        uri: format!("spotify:album:{id}"),
        title: a.1.into(),
        artist_names: by.name.clone(),
        artists: vec![by],
        art: art(id),
        color: Some(a.3),
        total_ms: tracks.iter().map(|t| t.duration_ms).sum(),
        tracks,
        year: a.4.into(),
        album_type: "ALBUM".into(),
        copyright: format!("© {} Small Hours Records", a.4),
        feed: feed("album", id),
        ..Default::default()
    }))
}
fn artist(id: &str) -> Option<Page> {
    let a = ARTISTS.iter().find(|a| a.0 == id)?;
    let own: Vec<&Record> = ALBUMS.iter().filter(|r| r.2 == id).collect();
    let mut top: Vec<Track> = own.iter().flat_map(|r| album_tracks(r)).collect();
    top.sort_by_key(|t| std::cmp::Reverse(t.playcount));
    top.truncate(10);
    let bio = format!("{} records at home, mostly at night, and releases an album when there is one. The live band is five people and a borrowed organ.", a.1);
    Some(Page::Artist(ArtistPage {
        uri: format!("spotify:artist:{id}"),
        name: a.1.into(),
        bio_html: bio.clone(),
        bio,
        monthly_listeners: a.3,
        followers: a.3 / 3,
        art: art(a.2),
        // Not everybody has a banner.
        header_art: if id == "teo" { ImageSet::default() } else { art(own.first().map_or(a.2, |r| r.0)) },
        related: ARTISTS.iter().filter(|r| r.0 != id).map(artist_card).collect(),
        appears_on: ALBUMS.iter().filter(|r| r.2 != id).take(3).map(album_card).collect(),
        latest: own.first().map(|r| album_card(r)),
        concerts: concerts_of(id),
        featuring: PLAYLISTS.iter().filter(|p| p.2 == "Spotify").map(list_card).collect(),
        feed: feed("artist", id),
        releases: ALBUMS
            .iter()
            .enumerate()
            .map(|(n, r)| {
                let kind = if n < 4 && r.2 != id { "Single" } else { "Album" };
                let facts = ReleaseFacts { kind: kind.into(), year: r.4.parse().ok(), date: format!("{}-07-17", r.4), songs: Some(r.5.len() as u64) };
                (format!("spotify:album:{}", r.0), facts)
            })
            .collect(),
        color: own.first().map(|r| r.3),
        top_tracks: top,
        albums: own.iter().map(|r| album_card(r)).collect(),
        singles: ALBUMS.iter().take(4).map(album_card).collect(),
        popular: ALBUMS.iter().take(1).chain(own.iter().rev().copied()).map(album_card).collect(),
        verified: a.3 > 500_000,
        ..Default::default()
    }))
}
fn show(id: &str) -> Page {
    let (name, by, book) = match id {
        "pod_slow" => ("Медленно", "Анна Рейн", false),
        "book" => ("The Lighthouse Inventory", "Tom Ashe", true),
        _ => ("Город говорит", "Студия на Лесной", false),
    };
    let topics = ["Кто рисует схемы метро", "Почему дворы звучат по-разному", "Ночная смена в пекарне", "Архив забытых вывесок", "Река подо льдом", "Последний трамвайный диспетчер"];
    let uri = format!("spotify:show:{id}");
    let mut episodes: Vec<_> = topics.iter().enumerate().map(|(i, t)| podcast::Episode {
        uri: format!("spotify:episode:{id}{i}"),
        name: if book { format!("Chapter {}", i + 1) } else { t.to_string() },
        show_uri: uri.clone(),
        show_name: name.into(),
        publisher: by.into(),
        description: "Разговор с людьми, которые держат город на своих местах.\n\nСегодня в студии трое гостей. Один двадцать лет ведёт журнал поломок, другая знает по имени каждого дежурного, а третий просто живёт напротив и всё видит из окна.\n\nВ конце выпуска читаем письма: почему в центре стало тише, кому писать про фонари и что делать, если под окном поселились грачи.\n\nСпасибо, что слушаете!".into(),
        transcript: Some("fixture".into()),
        duration_ms: 1_500_000 + i as u64 * 377_000,
        release_date: format!("2026-1{}-0{}T06:00:00Z", i % 3, i + 1),
        // One of them was begun, and one played to its end.
        played_ms: if i == 3 { 1_900_000 } else { 0 },
        finished: i == 1,
        art: art(id),
        playable: true,
        ..Default::default()
    }).collect();
    if !book {
        episodes.sort_by(|a, b| a.release_date.cmp(&b.release_date));
    }
    let tracks = episodes.iter().map(|e| e.as_track()).collect();
    let trailer = podcast::Episode { uri: format!("spotify:episode:{id}0"), name: "Город говорит: о чём это".into(), duration_ms: 53_000, art: art(id), playable: true, show_uri: uri.clone(), show_name: name.into(), ..Default::default() };
    let topics = ["Society", "Hobbies", "Technology"].map(|t| (t.to_string(), format!("spotify:genre:{t}")));
    let show = podcast::Show { rating: Some((4.87, 1230)), topics: topics.into(), trailer: (!book).then(|| Box::new(trailer)), uri, name: name.into(), publisher: by.into(), description: "Каждую среду одна история про город: кто его чинит, рисует, озвучивает и включает по утрам.".into(), art: art(id), playable: true, is_audiobook: book, is_podcast: !book, ..Default::default() };
    Page::Show(ShowPage { show, total_episodes: episodes.len() as u64, episodes, next_offset: None }, tracks)
}
/// The artist, who wrote and played most of it, and others with pages of their own.
pub fn credits(uri: &str) -> rustify_core::catalog::TrackCredits {
    use rustify_core::catalog::{CreditGroup, CreditPerson, TrackCredits};
    let lead = all_tracks().into_iter().find(|t| t.uri == uri).and_then(|t| t.artists.first().cloned()).unwrap_or_default();
    let who = |name: &str, role: &str| CreditPerson { name: name.into(), role: role.into(), uri: Some("spotify:artist:teo".into()) };
    let own = |role: &str| CreditPerson { name: lead.name.clone(), role: role.into(), uri: Some(lead.uri.clone()) };
    let group = |name: &str, people| CreditGroup { name: name.into(), people };
    TrackCredits {
        groups: vec![
            group("Artist", vec![own("Main Artist")]),
            group("Composition & Lyrics", vec![who("Струй Максим Никитович", "Composer"), who("Струй Максим Никитович", "Lyricist"), who("Клименко Данил Константинович", "Composer")]),
            group("Production & Engineering", vec![own("Producer"), who("Chris Blair", "Mastering Engineer")]),
            group("Performers", vec![own("Guitar")]),
        ],
        sources: vec!["Small Hours Records".into()],
    }
}
/// Songs that are related to another one, some of them from this catalog. One song has none, and one gets no answer.
pub fn relatives(uri: &str) -> Option<Vec<rustify_core::musicbrainz::Relative>> {
    use rustify_core::musicbrainz::{Relative, Tie};
    let all = all_tracks();
    let song = |tie, n: usize, year| Relative { tie, title: all[n % all.len()].title.clone(), artist: all[n % all.len()].artist_names.clone(), year, times: 1 };
    let other = |tie, title: &str, artist: &str, year| Relative { tie, title: title.into(), artist: artist.into(), year, times: 1 };
    if uri == all[1].uri || uri == all[2].uri {
        return (uri == all[1].uri).then(Vec::new);
    }
    let mut out = vec![song(Tie::Samples, 4, Some(1974)), other(Tie::Samples, "Platform Nine at Night", "The Lost Property Office", Some(1968)), other(Tie::BasedOn, "Canon for Two Kettles", "", None), song(Tie::SampledBy, 12, Some(2021))];
    out.extend((0..9).map(|n| song(Tie::Covers, 14 + n * 3, (n % 4 != 0).then_some(1999 + n as u16))));
    out.push(other(Tie::Remixes, "Undertow (Harbour Mix)", "Somebody Else", Some(2020)));
    Some(out)
}
/// An hour of two people.
pub fn transcript() -> podcast::Transcript {
    let lines = ["Добрый вечер, это «Город говорит».", "Сегодня говорим о том, что мы слышим каждый день и давно не замечаем. Начнём с самого простого: как звучит двор, в котором никого нет.", "Он никогда не бывает пустым. Всегда есть лифт, вентиляция, чей-то телевизор."];
    let parts = (0..600).map(|n| podcast::Said {
        start_ms: n * 6000,
        text: if n % 5 == 0 { format!("Спикер {}", n / 5 % 2 + 1) } else { lines[n as usize % 3].into() },
        is_speaker: n % 5 == 0,
    });
    podcast::Transcript { by_author: false, parts: parts.collect() }
}
/// The artists that are said to use AI. Only one of them is in this catalog.
pub fn ai_artists() -> Option<HashSet<String>> {
    Some((0..2_554).map(|n| format!("spotify:artist:{n:0>22}")).chain(["spotify:artist:mikro".into()]).collect())
}
/// A record that comes out in `left` seconds. One of its songs is out already.
pub fn announced(left: u64) -> rustify_core::prerelease::Announced {
    let by = artist_ref("juno");
    let names = ["Low Water", "Violet Tides", "Moon Clock", "Salt Arcade", "Undertow, Interlude", "Buoy", "Everyone on the Pier", "Drift", "Last Bus from the Sea"];
    let song = |(n, name): (usize, &&str)| {
        let mut artists = vec![by.clone()];
        if n == 3 {
            artists.push(artist_ref("mikro"))
        }
        Track {
            uri: if n == 1 { "spotify:track:towers1".into() } else { String::new() },
            title: (*name).into(),
            artist_names: artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", "),
            artists,
            duration_ms: 142_000 + n as u64 * 17_300,
            explicit: n == 2,
            playable: n == 1,
            art: art("marea"),
            ..Default::default()
        }
    };
    rustify_core::prerelease::Announced {
        uri: "spotify:prerelease:tides".into(),
        album: "spotify:album:towers".into(),
        title: "Violet Tides".into(),
        kind: "Album".into(),
        artists: vec![by.clone()],
        art: art("marea"),
        color: Some(0x3a4f9c),
        at: Some(crate::session::now_ms() / 1000 + left),
        tracks: names.iter().enumerate().map(song).collect(),
        copyright: "℗ 2027 Glass Arcade Records".into(),
        saved: Some(false),
    }
}
/// What the people that the listener follows have played. With `later` one of them has begun with another song.
pub fn friends_now(later: bool) -> Vec<rustify_core::friends::Friend> {
    use rustify_core::friends::{Friend, Named};
    let named = |uri: &str, name: &str| Named { uri: uri.into(), name: name.into() };
    let (songs, now) = (all_tracks(), crate::session::now_ms());
    // Who it is, their picture, minutes ago, the song, and the playlist it is played from.
    let people = [
        ("ida", "Ida", "avatar", 0, 3, Some(("m_rain", "Rainy windows"))),
        ("tomas", "Tomas Berg", "room", 4, 12, None),
        ("noor", "Noor", "stripes", 38, 7, Some(("m_late", "Late night drive"))),
        ("lev", "Лев Каменский", "", 190, 20, None),
        ("loop", "Loop Collective, the whole crew of it", "marea", 1_600, 1, Some(("m_gym", "Gym"))),
        ("juna.k", "juna.k", "badge", 9_000, 15, None),
    ];
    let mut all: Vec<Friend> = people
        .iter()
        .map(|(id, name, picture, minutes, song, list)| {
            let (new, n) = (later && *id == "noor", if later && *id == "noor" { 9 } else { *song });
            let t = &songs[n % songs.len()];
            let by = t.artists.first().cloned().unwrap_or_default();
            Friend {
                uri: format!("spotify:user:{id}"),
                name: (*name).into(),
                picture: if picture.is_empty() { ImageSet::default() } else { art(picture) },
                at: now - if new { 0 } else { minutes * 60_000 + 5_000 },
                playing: new || *minutes == 0,
                song: named(&t.uri, &t.title),
                artist: named(&by.uri, &by.name),
                cover: t.art.clone(),
                from: list.map(|(l, n)| named(&format!("spotify:playlist:{l}"), n)).or_else(|| t.album.as_ref().map(|a| named(&a.uri, &a.name))),
            }
        })
        .collect();
    all.sort_by_key(|f| std::cmp::Reverse((f.playing, f.at)));
    all
}
/// Who works on a playlist. Only the kitchen has more people than its owner.
pub fn people(uri: &str) -> Option<Vec<rustify_core::sharing::Person>> {
    use rustify_core::sharing::{Level, Person};
    let who = |id: &str, name: &str, picture: &str| Person {
        username: id.into(),
        name: name.into(),
        picture: if picture.is_empty() { ImageSet::default() } else { art(picture) },
        owner: id == "mira",
        level: Level::Contributor,
    };
    if uri == "spotify:playlist:m_road" {
        return Some(vec![who("mira", "Mira", "avatar")]);
    }
    uri.ends_with("m_kitchen").then(|| vec![who("mira", "Mira", "avatar"), who("ida", "Ida", "p_vera"), who("tomas", "Tomas Berg", "room"), who("loop", "Loop Collective, the whole crew of it", "marea"), who("lev", "Лев Каменский", "")])
}
/// A link into this playlist, or into a new Blend.
pub fn invitation(list: Option<&str>) -> Option<String> {
    Some(match list {
        Some(uri) => rustify_core::sharing::list_link(uri, "9f1c04de77ab"),
        None => "https://open.spotify.com/blend/taste-match/5b1f0c7d2e".into(),
    })
}
pub fn blend(id: &str) -> Option<rustify_core::sharing::Blend> {
    use rustify_core::sharing::{Blend, BlendState};
    let state = match id {
        "gone" => return None,
        "full" => BlendState::Full,
        "mine" => BlendState::Joined,
        _ => BlendState::Open,
    };
    let people = people("spotify:playlist:m_kitchen")?.into_iter().skip(1).take(if id == "both" { 1 } else { 4 }).collect();
    Some(Blend { title: "Join Ida’s Blend".into(), about: "One playlist from what all of you play".into(), people, state, list: (state == BlendState::Joined).then(|| "spotify:playlist:blend".into()) })
}
pub fn friends() -> Option<Vec<rustify_core::friends::Friend>> {
    Some(friends_now(false))
}
/// What the search field offers while one types.
pub fn suggestions(q: &str) -> Option<rustify_core::catalog::Suggestions> {
    let q_low = q.to_lowercase();
    let tracks = all_tracks();
    let near = |s: &str| s.to_lowercase().contains(&q_low);
    let words = tracks.iter().map(|t| t.title.to_lowercase()).filter(|t| t.starts_with(&q_low)).take(3).collect();
    let who = ARTISTS.iter().map(artist_card).filter(|c| near(&c.title)).map(|c| (RecentItem { subtitle: "Artist".into(), ..recent_item_from_card(&c) }, false));
    let songs = tracks.iter().filter(|t| near(&t.title)).map(|t| (RecentItem { subtitle: format!("Track · {}", t.artist_names), ..recent_item_from_track(t) }, t.explicit));
    Some(rustify_core::catalog::Suggestions { query: q.into(), words, items: who.chain(songs).take(9).collect() })
}
fn makers() -> HashMap<String, String> {
    ALBUMS.iter().map(|a| (format!("spotify:album:{}", a.0), format!("spotify:artist:{}", a.2))).collect()
}
fn search(q: &str) -> Page {
    let q = q.to_lowercase();
    let has = |s: &str| s.to_lowercase().contains(&q);
    let tracks: Vec<Track> = all_tracks().into_iter().filter(|t| has(&t.title) || has(&t.artist_names)).collect();
    let artists: Vec<Card> = ARTISTS.iter().filter(|a| has(a.1)).map(artist_card).collect();
    // Spotify answers the name of a genre with the genre.
    let Page::Browse(genres) = browse() else { unreachable!() };
    let genre = genres.iter().find(|g| g.title.to_lowercase() == q);
    let genre = genre.map(|g| Card { art: g.art.clone(), ..card(g.uri.clone(), EntityKind::Other, &g.title, "Genre", "") });
    let data = SearchData {
        query: q.clone(),
        top: genre.map(TopResult::Card).or_else(|| artists.first().cloned().map(TopResult::Card)).or_else(|| tracks.first().cloned().map(TopResult::Track)),
        albums: ALBUMS.iter().filter(|a| has(a.1) || has(&artist_ref(a.2).name)).map(album_card).chain((q == "tides").then(|| announced(1_000_000).card())).collect(),
        playlists: if tracks.is_empty() { Vec::new() } else { PLAYLISTS.iter().map(list_card).collect() },
        artists,
        tracks,
        makers: makers(),
        ..Default::default()
    };
    Page::Search(data)
}
/// Towns with their place, the region and the country.
const TOWNS: [(&str, &str, &str); 6] = [("Bergen", "u4ez", "Vestland, Norway"), ("Berlin", "u33d", "Berlin, Germany"), ("Berlin", "drsz", "New Hampshire, United States"), ("Bern", "u0m7", "Bern, Switzerland"), ("Oslo", "u4xs", "Oslo, Norway"), ("Санкт-Петербург", "udtt", "Россия")];
pub fn towns(name: &str) -> Option<Vec<Town>> {
    let name = name.to_lowercase();
    // The name of a town that Spotify does not answer to.
    let of = |(n, t): (usize, &(&str, &str, &str))| Town { id: (1000 + n).to_string(), place: t.1.into(), name: t.0.into(), whole: format!("{}, {}", t.0, t.2) };
    (name != "offline").then(|| TOWNS.iter().enumerate().filter(|(_, t)| t.0.to_lowercase().starts_with(&name)).map(of).collect())
}
/// The `n`-th concert of the artist `id`, so many days from now.
fn concert_of(id: &str, n: usize, days: i64, city: &str) -> Concert {
    let who = artist_ref(id);
    let at = stats::iso(stats::day_of(session::now_ms() / 1000) + days);
    let halls = ["Harbour Hall", "The Lamp Room", "Kulturhuset", "Дом культуры на Лесной", "Old Tram Depot", "Philharmonic Hall, Great Hall on the second floor"];
    let art = ARTISTS.iter().find(|a| a.0 == id).map_or(ImageSet::default(), |a| art(a.2));
    Concert {
        uri: format!("spotify:concert:{id}{n}"),
        title: who.name.clone(),
        at: if n == 4 { at } else { format!("{at}T{}:{}", 18 + n % 4, ["00", "30"][n % 2]) },
        city: city.into(),
        venue: halls[n % halls.len()].into(),
        artists: vec![who],
        art,
        canceled: n == 3,
    }
}
fn concerts_of(id: &str) -> Vec<Concert> {
    let cities = ["Oslo", "Bergen", "Berlin", "Санкт-Петербург", "Bern", "Ghent", "Llanfairpwllgwyngyllgogerychwyrndrobwllllantysiliogogogoch", "Porto", "Leeds"];
    let many = match id {
        "vera" => 9,
        "juno" => 1,
        // Of most of them Spotify knows none.
        _ => 0,
    };
    (0..many).map(|n| concert_of(id, n, 6 + n as i64 * 11, cities[n])).collect()
}
/// What is on in a town. The list comes in two parts.
pub fn events(town: &str, days: Option<(String, String)>, next: Option<&str>) -> Option<Events> {
    let fits = |c: &Concert| days.as_ref().is_none_or(|(from, to)| c.day() >= from.as_str() && c.day() <= to.as_str());
    let some = |from: usize, many: usize| (from..from + many).map(|n| concert_of(ARTISTS[n % ARTISTS.len()].0, 10 + n, n as i64 * 3, town)).filter(fits).collect::<Vec<_>>();
    match town {
        "Berlin" => None,
        "Bern" => Some(Events::default()),
        _ if next.is_some() => Some(Events { all: some(24, 9), ..Default::default() }),
        _ => Some(Events { picked: some(3, 3), all: some(0, 24), next: Some("more".into()) }),
    }
}
fn concert(uri: &str) -> Option<ConcertPage> {
    let id = uri.rsplit(':').next()?;
    let (who, n) = id.split_at(id.find(|c: char| c.is_ascii_digit())?);
    let n: usize = n.parse().ok()?;
    let page = concerts_of(who).into_iter().find(|c| c.uri == uri).unwrap_or_else(|| concert_of(who, n, n as i64 * 3, "Oslo"));
    let offer = |seller: &str, price: &str, gone: bool| Offer { seller: seller.into(), link: format!("https://tickets.example/{id}/{}", seller.len()), gone, price: price.into() };
    let others = ARTISTS.iter().filter(|a| a.0 != who).take(2);
    Some(ConcertPage {
        doors: if n == 4 { String::new() } else { format!("{}:30", 17 + n % 4) },
        age: if n % 2 == 1 { "18+".into() } else { String::new() },
        artists: std::iter::once(who).chain(others.map(|a| a.0)).map(|a| (artist_ref(a), ARTISTS.iter().find(|r| r.0 == a).map_or(ImageSet::default(), |r| art(r.2)))).collect(),
        offers: if n == 4 { Vec::new() } else { vec![offer("Small Hours Tickets", "45.50 EUR", false), offer("Harbour Hall", "", false), offer("Second Row Resale", "120 EUR", true)] },
        related: (0..3).map(|i| concert_of(ARTISTS[i + 1].0, 20 + i, 2 + i as i64 * 5, &page.city)).collect(),
        concert: page,
        ..Default::default()
    })
}
fn browse() -> Page {
    Page::Browse(
        [("Indie", 0xb06a4e, "water"), ("Electronic", 0x5c4bb8, "arcade"), ("Ambient", 0x4f8f7c, "mint"), ("Русский рок", 0xc2352b, "oda"), ("Jazz", 0xb8702f, "hills"), ("Focus", 0x1b5a63, "ferry"), ("Sleep", 0x55309c, "towers"), ("City pop", 0x2a3478, "rain")]
            .map(|(t, color, c)| BrowseCard { uri: format!("spotify:genre:{c}"), title: t.into(), color, art: art(c) })
            .to_vec(),
    )
}
/// The page of a genre with every kind of section, or one of its sections alone.
fn genre(uri: &str) -> GenrePage {
    let Page::Browse(tiles) = browse() else { return GenrePage::default() };
    let shelf = |title: &str, cards: Vec<Card>| HomeSection { title: title.into(), uri: format!("spotify:section:{}", title.to_lowercase().replace(' ', "-")), total: 20, cards, ..Default::default() };
    let lists: Vec<Card> = PLAYLISTS.iter().map(list_card).collect();
    if uri.starts_with("spotify:section:") {
        let cards = lists.into_iter().chain(ALBUMS.iter().map(album_card)).collect();
        return GenrePage { title: "Popular playlists".into(), sections: vec![GenreSection { shelf: shelf("Popular playlists", cards), whole: true, ..Default::default() }], ..Default::default() };
    }
    let (title, color) = tiles.iter().find(|t| t.uri == uri).map_or(("Genre".to_string(), None), |t| (t.title.clone(), Some(t.color)));
    let sections = vec![
        GenreSection { shelf: shelf("Popular playlists", lists), ..Default::default() },
        GenreSection { shelf: shelf("New releases", ALBUMS.iter().map(album_card).collect()), ..Default::default() },
        GenreSection { shelf: shelf("Browse more", Vec::new()), tiles: tiles.clone(), whole: true, ..Default::default() },
        GenreSection { tiles, related: true, ..Default::default() },
    ];
    GenrePage { title, color, sections, ..Default::default() }
}
fn recents() -> Page {
    let cards = ALBUMS.iter().map(album_card).chain(PLAYLISTS.iter().map(list_card)).chain(ARTISTS.iter().map(artist_card));
    let mut items: Vec<RecentItem> = cards.map(|c| recent_item_from_card(&c)).collect();
    // One song on repeat, and the album it is from.
    let (song, album) = (recent_item_from_track(&all_tracks()[1]), items[0].clone());
    for (at, item) in [(0, &song), (3, &song), (4, &album), (8, &song)] {
        items.insert(at, item.clone())
    }
    for (i, item) in items.iter_mut().enumerate() {
        item.added_at = format!("2026-12-{:02}T19:00:00Z", 22 - i as u32 / 3)
    }
    Page::Recent(RecentsPage { total_count: items.len() as u64, items, next_offset: None })
}
fn words(uri: &str) -> Page {
    let timed = uri.ends_with("water1");
    let line = |(i, w): (usize, &&str)| {
        let start_ms = 9_000 + i as u64 * 5_400;
        let begins = w.char_indices().filter(|(at, _)| *at == 0 || w[..*at].ends_with(' '));
        let syllables = begins.enumerate().filter(|_| timed).map(|(n, (start, _))| lyrics::Syllable { start, start_ms: start_ms + n as u64 * 560, end_ms: None }).collect();
        lyrics::LyricLine { start_ms, words: w.to_string(), syllables, ..Default::default() }
    };
    let lines = LYRICS.iter().enumerate().map(line).collect();
    Page::Lyrics(lyrics::Lyrics { sync_type: if timed { "LINE_SYNCED" } else { "UNSYNCED" }.into(), lines, provider_display_name: Some("Rustify fixtures".into()), ..Default::default() })
}
fn build(r: &Route) -> Option<Page> {
    let item = |u: &str| -> Option<Page> {
        let id = u.rsplit(':').next()?;
        match u {
            LIKED => return Some(list(LIKED, "Liked Songs", "You", "", None, mix(11, 64))),
            "spotify:playlist:saved" => return Some(list(u, "Late night synthwave", "You", "", None, dj_set(false))),
            BAD_EMPTY => return Some(list(u, "Новый плейлист", "You", "", None, Vec::new())),
            BAD_HUGE => return Some(list(u, "Everything, shuffled", "You", "", Some("m_late"), mix(17, 3000))),
            BAD_FIELDS => {
                let blank = Track { uri: "spotify:track:blank".into(), playable: true, ..Default::default() };
                return Some(Page::Album(AlbumPage { uri: u.into(), tracks: vec![blank.clone(), Track { title: LONG.into(), ..blank }], ..Default::default() }));
            }
            _ => (),
        }
        match u.split(':').nth(1)? {
            "album" => album(id),
            "artist" => artist(id),
            "show" => Some(show(id)),
            "prerelease" => Some(Page::Coming(announced(19 * 86_400 + 4 * 3_600 + 27 * 60))),
            "episode" => match show("pod_city") { Page::Show(s, _) => s.episodes.into_iter().next().map(Page::Episode), _ => None },
            "track" => all_tracks().into_iter().find(|t| t.uri == u).map(Page::Track),
            _ => match PLAYLISTS.iter().find(|p| p.0 == id) {
                Some(p) => Some(list(u, p.1, p.2, p.3, Some(p.0), mix(5 + id.len(), 34))),
                None => Some(list(u, "Daily Mix", "Spotify", "Vera Lund, Ода, Juno Vale and more", Some("m_late"), mix(13, 50))),
            },
        }
    };
    match r {
        Route::Home(f) => Some(Page::Home(home(f))),
        Route::Search(q) if q.is_empty() => match browse() {
            Page::Browse(tiles) => Some(Page::Browse(concerts::with_events(tiles))),
            _ => None,
        },
        Route::Search(q) => Some(search(q)),
        Route::Library(f) if f.is_empty() => Some(Page::Library(library())),
        Route::Library(_) => Some(Page::Library(LibraryV3 { items: library().items.into_iter().filter(|i| i.kind == LibraryKind::Playlist).collect(), total_count: 4 })),
        Route::Item(u, _) => item(u),
        Route::Cards(_) => None,
        Route::Genre(u) => Some(Page::Genre(genre(u))),
        Route::Author(_) => {
            let books = vec![show_card("book", "The Lighthouse Inventory", "Read by Tom Ashe")];
            let sections = vec![GenreSection { shelf: HomeSection { total: 1, cards: books, ..Default::default() }, whole: true, ..Default::default() }];
            Some(Page::Genre(GenrePage { title: "Tom Ashe".into(), about: "Writes about lamps, and about who puts them out.".into(), sections, ..Default::default() }))
        }
        Route::Section(uri) if home("").sections.iter().any(|s| s.uri == *uri) => {
            let s = home("").sections.into_iter().find(|s| s.uri == *uri)?;
            Some(Page::Cards(CardPage { title: s.title, cards: s.cards, ..Default::default() }))
        }
        Route::Section(_) => Some(Page::Cards(CardPage { title: "Whole shelf".into(), cards: ALBUMS.iter().map(album_card).chain(PLAYLISTS.iter().map(list_card)).collect(), ..Default::default() })),
        Route::Shelf(_, shelf) => Some(Page::Cards(CardPage { title: pages::shelf_title(*shelf, "Vera Lund"), cards: ARTISTS.iter().map(artist_card).collect(), ..Default::default() })),
        Route::Records(u) => match item(u) {
            Some(Page::Artist(a)) => Some(Page::Records(a)),
            _ => None,
        },
        Route::Recents(_) => Some(recents()),
        Route::Profile | Route::Settings => Some(Page::Profile(actions::UserProfile { uri: "spotify:user:mira".into(), username: "mira".into(), display_name: "Mira".into(), avatar: art("avatar"), ..Default::default() })),
        Route::Lyrics(u) => Some(words(u)),
        Route::User(u) => Some(Page::User(UserProfileView {
            uri: u.clone(),
            username: "loop".into(),
            display_name: "Loop Collective".into(),
            image: art("lime"),
            followers: 1_204,
            following: 38,
            location: "Tbilisi".into(),
            is_verified: true,
            bio: "Four people, two drum machines. New loops on Fridays.".into(),
            public_playlists: PLAYLISTS.iter().map(list_card).collect(),
            total_public_playlists: PLAYLISTS.len() as u64,
            recent_artists: ARTISTS.iter().take(6).map(artist_card).collect(),
            ..Default::default()
        })),
        Route::Tour(u, place) => {
            let id = u.rsplit(':').next()?;
            let all = concerts_of(id);
            let near = all.iter().filter(|c| !place.is_empty() && TOWNS.iter().any(|t| t.1 == place && t.0 == c.city)).cloned().collect();
            Some(Page::Tour(Tour { artist: artist_ref(id), near, all }))
        }
        Route::Concert(u) => concert(u).map(|c| Page::Concert(Box::new(c))),
        Route::Files | Route::Themes | Route::Theme(_) | Route::Stats | Route::Journey | Route::Concerts => None,
    }
}
/// A few lines of the list of AutoEq, and filters as its files have them.
pub const HEADPHONES: &str = "\
- [AKG K371](./oratory1990/over-ear/AKG%20K371)
- [AKG K240 Studio](./oratory1990/over-ear/AKG%20K240%20Studio)
- [AKG K701](./oratory1990/over-ear/AKG%20K701)
- [Apple AirPods Max](./oratory1990/over-ear/Apple%20AirPods%20Max)
- [Apple AirPods Pro](./crinacle/711%20in-ear/Apple%20AirPods%20Pro)
- [Audio-Technica ATH-M50x](./oratory1990/over-ear/Audio-Technica%20ATH-M50x)
- [Beyerdynamic DT 880 (250 Ohm)](./Auriculares%20Argentina/over-ear/Beyerdynamic%20DT%20880%20(250%20Ohm))
- [Etymotic ER4SR](./oratory1990/in-ear/Etymotic%20ER4SR)
- [Focal Clear](./oratory1990/over-ear/Focal%20Clear)
- [HIFIMAN Sundara](./crinacle/GRAS%2043AG-7%20over-ear/HIFIMAN%20Sundara)
- [HIFIMAN Edition XS](./oratory1990/over-ear/HIFIMAN%20Edition%20XS)
- [Koss Porta Pro](./oratory1990/over-ear/Koss%20Porta%20Pro)
- [Koss KSC75](./oratory1990/over-ear/Koss%20KSC75)
- [Meze 99 Classics](./oratory1990/over-ear/Meze%2099%20Classics)
- [Moondrop Aria](./oratory1990/in-ear/Moondrop%20Aria)
- [Moondrop Blessing 2](./oratory1990/in-ear/Moondrop%20Blessing%202)
- [Philips SHP9500](./oratory1990/over-ear/Philips%20SHP9500)
- [Sennheiser HD 600](./oratory1990/over-ear/Sennheiser%20HD%20600)
- [Sennheiser HD 650](./oratory1990/over-ear/Sennheiser%20HD%20650)
- [Sennheiser HD 800 S](./oratory1990/over-ear/Sennheiser%20HD%20800%20S)
- [Sennheiser HD 25](./Rtings/Bruel%20&%20Kjaer%205128%20over-ear/Sennheiser%20HD%2025)
- [Shure SE215](./oratory1990/in-ear/Shure%20SE215)
- [Sony MDR-7506](./oratory1990/over-ear/Sony%20MDR-7506)
- [Sony WH-1000XM4](./oratory1990/over-ear/Sony%20WH-1000XM4)
- [Sony WH-1000XM5](./oratory1990/over-ear/Sony%20WH-1000XM5)
- [Sony WF-1000XM4](./oratory1990/in-ear/Sony%20WF-1000XM4)
- [Samsung Galaxy Buds2 Pro](./oratory1990/in-ear/Samsung%20Galaxy%20Buds2%20Pro)
- [Final Audio E500](./oratory1990/in-ear/Final%20Audio%20E500)
- [Audeze LCD-X](./Kuulokenurkka/over-ear/Audeze%20LCD-X)
";
pub fn headphone_filters(name: &str) -> &'static str {
    if name.starts_with("Sennheiser") {
        "Preamp: -6.1 dB\nFilter 1: ON LSC Fc 105 Hz Gain 6.4 dB Q 0.70\nFilter 2: ON PK Fc 131 Hz Gain -2.6 dB Q 0.52\nFilter 3: ON PK Fc 1265 Hz Gain -1.6 dB Q 1.99\nFilter 4: ON PK Fc 3286 Hz Gain -2.2 dB Q 2.70\nFilter 5: ON HSC Fc 10000 Hz Gain -2.9 dB Q 0.70"
    } else {
        "Preamp: -3.7 dB\nFilter 1: ON LSC Fc 105 Hz Gain -3.6 dB Q 0.70\nFilter 2: ON PK Fc 197 Hz Gain -3.0 dB Q 0.60\nFilter 3: ON PK Fc 2950 Hz Gain 3.7 dB Q 1.92\nFilter 4: ON PK Fc 6100 Hz Gain -4.4 dB Q 3.00\nFilter 5: ON HSC Fc 10000 Hz Gain -2.0 dB Q 0.70"
    }
}
const MOODS: [&str; 16] = ["Fast", "Sad", "Aggressive", "Energetic", "Rap", "Alternative Pop", "Dark", "Alternative Rock", "Happy", "Chill", "Indie", "Melancholic", "Party", "Acoustic", "Dream Pop", "Electronic"];
pub fn moods() -> Vec<rustify_core::moods::Mood> {
    MOODS.iter().map(|m| rustify_core::moods::Mood { title: (*m).into(), query: format!("tags contains {}", m.to_lowercase()) }).collect()
}
/// Who made these songs, with their covers.
pub fn known(uris: &[String]) -> HashMap<String, rustify_core::songs::Song> {
    let song = |t: Track| rustify_core::songs::Song {
        artists: t.artists.iter().map(|a| (a.uri.clone(), a.name.clone())).collect(),
        album: t.album.as_ref().map(|a| (a.uri.clone(), a.name.clone())).unwrap_or_default(),
        art: t.art.pick(300).unwrap_or_default(),
        ms: t.duration_ms,
        ..Default::default()
    };
    all_tracks().into_iter().filter(|t| uris.contains(&t.uri)).map(|t| (t.uri.clone(), song(t))).collect()
}
/// Three of those for each song, the same on every run.
pub fn tags(uris: &[String]) -> HashMap<String, Vec<String>> {
    let of = |u: &String| {
        let n = u.bytes().fold(7usize, |n, b| n.wrapping_mul(31).wrapping_add(b as usize));
        [n, n / 7, n / 77].map(|n| MOODS[n % MOODS.len()].to_lowercase()).to_vec()
    };
    uris.iter().map(|u| (u.clone(), of(u))).collect()
}
/// A tempo between 118 and 133 and some key for each song, the same on every run.
pub fn tempos(uris: &[String]) -> HashMap<String, rustify_core::mix::Tempo> {
    let of = |u: &String| {
        let n = u.bytes().fold(7u32, |n, b| n.wrapping_mul(31).wrapping_add(b as u32));
        rustify_core::mix::Tempo { bpm: 118. + (n % 16) as f32, key: format!("{}{}", n / 16 % 12 + 1, if n % 2 == 0 { "A" } else { "B" }), color: None }
    };
    uris.iter().map(|u| (u.clone(), of(u))).collect()
}
/// What DJ picks, at first and when it is asked again.
pub fn dj_set(again: bool) -> Vec<Track> {
    if again { mix(9, 24).into_iter().step_by(2).chain(mix(7, 6)).collect() } else { mix(7, 18) }
}
/// Songs that fit a playlist, without those that are not wanted.
pub fn suggested(skip: &[String]) -> Vec<Track> {
    all_tracks().into_iter().filter(|t| !skip.contains(&t.uri)).step_by(2).take(14).collect()
}
/// When these songs came out. Of some only the year is known, and of a few nothing at all.
pub fn released(uris: &[String]) -> HashMap<String, u32> {
    let of = |u: &String| {
        let n = u.bytes().fold(3u32, |n, b| n.wrapping_mul(31).wrapping_add(b as u32));
        let year = (1968 + n % 58) * 10_000;
        (n % 11 > 0).then_some(if n % 5 == 0 { year } else { year + (n / 58 % 12 + 1) * 100 + n / 700 % 28 + 1 })
    };
    uris.iter().filter_map(|u| Some((u.clone(), of(u)?))).collect()
}
/// Some albums came out on this day or shortly before it, in other years.
pub fn albums_released(uris: &[String], today: i64) -> HashMap<String, u32> {
    let day = |n: usize| {
        let (y, m, d) = civil_from_days(today - n as i64 % 5);
        ((y - 1 - 7 * n as i64) * 10_000 + m * 100 + d) as u32
    };
    uris.iter().enumerate().map(|(n, u)| (u.clone(), if n % 3 == 2 { 20_130_000 } else { day(n) })).collect()
}
pub fn grid(uri: &str) -> rustify_core::mix::Grid {
    let beat = 60_000. / tempos(&[uri.into()])[uri].bpm;
    let length = all_tracks().iter().find(|t| t.uri == uri).map_or(180_000, |t| t.duration_ms) as f32;
    let beats = (0..(length / beat) as usize).map(|n| ((n as f32 * beat) as u32, n % 4 == 0)).collect();
    let wave = (0..(length / 25.) as usize).map(|n| {
        let (kick, slow) = (1. - (n as f32 * 25. / beat).fract(), 0.6 + 0.4 * (n as f32 * 0.004).sin());
        [(230. * kick * slow) as u8, (120. * slow) as u8, 60]
    });
    rustify_core::mix::Grid { beats, wave: wave.collect() }
}
/// A song with verses and choruses, for its wave. Those of one album have none.
pub fn song(uri: &str) -> rustify_core::mix::Grid {
    let seed = uri.bytes().fold(7usize, |s, b| s.wrapping_mul(31).wrapping_add(b as usize));
    let noise = |n: usize| ((n.wrapping_mul(7_919) ^ seed).wrapping_mul(2_654_435_761) >> 7) % 1000;
    let parts = [0.28, 0.5, 0.85, 0.55, 0.9, 0.35, 1., 0.3];
    let wave = (0..if uri.contains("ferry") { 0 } else { 8_000 }).map(|n| {
        let level = parts[(n / 1000 + (n % 1000 > 700 + seed % 200) as usize) % 8] * (0.72 + 0.28 * noise(n / 31) as f32 / 1000.);
        [230., 170., 110.].map(|v: f32| (v * level) as u8)
    });
    rustify_core::mix::Grid { beats: Vec::new(), wave: wave.collect() }
}
/// Answers a route from the fixtures. `None` means fixtures are off and the network applies.
pub async fn page(r: &Route) -> Option<Result<Page, SpotifyError>> {
    if !active() || *r == Route::Files {
        return None;
    }
    if r.uri() == BAD_ENDLESS {
        std::future::pending::<()>().await;
    }
    tokio::time::sleep(LATENCY).await;
    let offline = || SpotifyError::Io(std::io::Error::other("fixture: offline"));
    Some(if r.uri() == BAD_OFFLINE { Err(offline()) } else { build(r).ok_or_else(offline) })
}

#[test]
fn every_linked_page_exists() {
    let Page::Home(h) = build(&Route::home()).unwrap() else { panic!("home") };
    for c in h.sections.iter().flat_map(|s| &s.cards) {
        let route = Route::link(&c.uri).unwrap_or_else(|| panic!("no route for {}", c.uri));
        assert!(build(&route).is_some(), "{}", c.uri);
    }
    let uris: HashSet<_> = all_tracks().into_iter().map(|t| t.uri).collect();
    assert_eq!(uris.len(), all_tracks().len());
}

/// Somebody in a Jam, as Spotify describes them.
pub fn jammer(id: &str, name: &str, picture: &str, came: u64) -> serde_json::Value {
    let url = art(picture).sources.first().map(|s| s.url.clone()).unwrap_or_default();
    serde_json::json!({ "id": format!("m-{id}"), "username": id, "display_name": name, "large_image_url": url, "is_current_user": id == "mira", "joined_timestamp": came })
}
/// A Jam of the first of these people at this time.
pub fn jam_of(people: Vec<serde_json::Value>, at: u64) -> serde_json::Value {
    let (host, device) = (people[0]["id"].clone(), if people[0]["username"] == "mira" { "Rustify" } else { "Kitchen" });
    serde_json::json!({
        "session_id": format!("jam-{}", host.as_str().unwrap_or_default()),
        "join_session_token": "3vYQ7fKq2Lw9ZbT1xAa5Rd",
        "session_owner_id": host,
        "session_members": people,
        "is_session_owner": device == "Rustify",
        "active": true,
        "queue_only_mode": false,
        "maxMemberCount": 32,
        "timestamp": at,
        "host_device_info": { "device_name": device },
        "user_capabilities": { "invite": true, "remove_participants": true },
    })
}
pub fn jam(ask: jam::Ask) -> jam::News {
    use jam::{Ask, News};
    use rustify_core::jam::{push, Push, Session, Trouble};
    let read = |v: serde_json::Value| match push(&v) {
        Some(Push::Now(s)) => *s,
        _ => Session::default(),
    };
    let friends = || vec![jammer("ida", "Ida", "p_vera", 1), jammer("tomas", "Tomas Berg", "room", 2), jammer("lev", "Лев Каменский", "", 3)];
    match ask {
        Ask::Now => News::Now(Ok(None)),
        Ask::Start => News::Began(Ok(read(jam_of(vec![jammer("mira", "Mira", "avatar", 1)], 10)))),
        Ask::Look(token) => {
            let found = match token.as_str() {
                "over" => Err(Trouble::Over),
                "away" => Err(Trouble::Away),
                _ => Ok(read(jam_of(friends(), 10))),
            };
            News::Looked(token, found)
        }
        Ask::Join(token) => {
            let mut all = friends();
            all.push(jammer("mira", "Mira", "avatar", 9));
            let found = if token == "free" { Err(Trouble::Refused) } else { Ok(read(jam_of(all, 11))) };
            News::Joined(token, found)
        }
        Ask::Leave(..) => News::Left(Ok(())),
        Ask::Remove(_, who) => {
            let done = who != "m-loop";
            News::Removed(who, done)
        }
        Ask::AddOnly(on) => News::AddOnly(on, true),
        Ask::Add(_, _, title) => News::Added(title, Ok(())),
    }
}
