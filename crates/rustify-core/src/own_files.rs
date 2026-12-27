//! Files of the listener in the library of Spotify: the ones that the official program found on a disk or
//! imported. Their sound comes from the file, where this computer has it.
//! Nothing about them is documented, so whatever cannot be read is passed over.
use crate::catalog::{parse_track, AlbumRef, ArtistRef, Track};
use crate::local_files::{self, LocalFile};
use serde_json::Value;

/// How far the lengths of a file and of its entry may be apart. Spotify only writes down whole seconds.
const APART_MS: u64 = 2000;

/// Whether the name of a type or the kind in a URI speaks of files of the listener.
fn speaks_of_files(word: &str) -> bool {
    let word = word.to_lowercase();
    ["local", "upload", "import", "personal", "userfile", "useraudio"].iter().any(|w| word.contains(w))
}
fn own_uri(uri: &str) -> bool {
    uri.strip_prefix("spotify:").and_then(|u| u.split(':').next()).is_some_and(speaks_of_files)
}

/// Whether the list `uri` of the library holds them.
pub(crate) fn is_collection(uri: &str) -> bool {
    uri.rsplit(':').next().is_some_and(speaks_of_files)
}

/// The song in `item`, which is a row of a playlist or of the library, if it is a file of the listener.
pub fn read(item: &Value) -> Option<Track> {
    let data = item.get("data").filter(|d| d.is_object()).unwrap_or(item);
    let text = |at: &str| data.pointer(at).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    let uri = text("/uri").or_else(|| text("/_uri")).or_else(|| item.get("_uri").or_else(|| item.get("uri")).and_then(Value::as_str)).unwrap_or("");
    let kind = text("/__typename").unwrap_or("");
    if kind == "NotFound" || !own_uri(uri) && (kind == "Track" || !speaks_of_files(kind)) {
        return None;
    }
    let told = of_uri(uri);
    let mut track = parse_track(data, uri);
    track.title = text("/name").or_else(|| text("/title")).map(str::to_owned).or_else(|| Some(told.as_ref()?.title.clone()))?;
    if track.artists.is_empty() {
        let name = ["/artistName", "/artist/name", "/artist"].iter().find_map(|at| text(at));
        let name = name.map(str::to_owned).or_else(|| Some(told.as_ref()?.artist_names.clone())).unwrap_or_default();
        track.artists = Some(ArtistRef { uri: String::new(), name: name.clone() }).filter(|a| !a.name.is_empty()).into_iter().collect();
        track.artist_names = name
    }
    if track.album.is_none() {
        let name = ["/albumOfTrack/name", "/albumName", "/album/name", "/album"].iter().find_map(|at| text(at));
        track.album = name.map(|n| AlbumRef { uri: String::new(), name: n.to_owned() }).or_else(|| told.as_ref()?.album.clone())
    }
    if track.duration_ms == 0 {
        let long = ["/duration/milliseconds", "/durationMs", "/duration_ms"].iter().find_map(|at| data.pointer(at)?.as_u64());
        track.duration_ms = long.or_else(|| Some(told.as_ref()?.duration_ms)).unwrap_or(0)
    }
    if !local_files::is_local_uri(&track.uri) {
        // From here on it is a file like the others, with all that those can and cannot do.
        track.uri = uri_of(&track)
    }
    track.playable = false;
    Some(track)
}

fn uri_of(t: &Track) -> String {
    let album = t.album.as_ref().map_or("", |a| a.name.as_str());
    let word = local_files::enc_component;
    format!("spotify:local:{}:{}:{}:{}", word(&t.artist_names), word(album), word(&t.title), t.duration_ms / 1000)
}
/// What `spotify:local:artist:album:title:length` says.
fn of_uri(uri: &str) -> Option<Track> {
    let mut parts = uri.strip_prefix("spotify:local:")?.split(':');
    let mut word = || parts.next().map(plain_text);
    let (artist, album, title, long) = (word()?, word()?, word()?, word()?);
    if title.is_empty() || parts.next().is_some() {
        return None;
    }
    let long: u64 = long.parse().unwrap_or(0);
    Some(Track {
        uri: uri.to_owned(),
        title,
        artists: Some(ArtistRef { uri: String::new(), name: artist.clone() }).filter(|a| !a.name.is_empty()).into_iter().collect(),
        artist_names: artist,
        album: Some(AlbumRef { uri: String::new(), name: album }).filter(|a| !a.name.is_empty()),
        // Spotify counts seconds, and Rustify thousandths of them. No song is ten hours long.
        duration_ms: if long < 36_000 { long * 1000 } else { long },
        playable: false,
        ..Default::default()
    })
}
/// A part of such a URI without its signs.
fn plain_text(part: &str) -> String {
    let (mut out, mut at, b) = (Vec::with_capacity(part.len()), 0, part.as_bytes());
    while at < b.len() {
        let hex = |n: usize| b.get(n).and_then(|c| (*c as char).to_digit(16));
        match (b[at], hex(at + 1), hex(at + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                at += 3;
                continue;
            }
            (b'+', ..) => out.push(b' '),
            (c, ..) => out.push(c),
        }
        at += 1
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The file behind the entry `uri` of a playlist, by its name and its length.
pub(crate) fn find<'a>(uri: &str, files: &'a [LocalFile]) -> Option<&'a LocalFile> {
    let song = of_uri(uri)?;
    let same = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let (title, artist) = (same(&song.title), same(&song.artist_names));
    let fits = |f: &&LocalFile| {
        let named = same(&f.title) == title || f.path.file_stem().is_some_and(|n| same(&n.to_string_lossy()) == title);
        let by = same(&f.artist) == artist;
        let apart = song.duration_ms.abs_diff(f.duration_ms);
        // An imported file may be by the listener, whoever sings. Its length tells it from others with its name.
        let known = song.duration_ms > 0 && f.duration_ms > 0;
        (f.playable && named && if known { apart <= APART_MS } else { by }).then_some((!by, apart))
    };
    files.iter().filter_map(|f| Some((fits(&f)?, f))).min_by_key(|(order, _)| *order).map(|(_, f)| f)
}

/// Finds out which of those files this computer has. Reads the list of its files, if there are any.
/// Returns whether that changed for one of them.
pub fn look_here(tracks: &mut [Track]) -> bool {
    if !tracks.iter().any(|t| local_files::is_local_uri(&t.uri)) {
        return false;
    }
    let files = local_files::load_registry();
    let mut changed = false;
    for t in tracks.iter_mut().filter(|t| local_files::is_local_uri(&t.uri)) {
        let here = files.iter().find(|f| f.uri == t.uri).or_else(|| find(&t.uri, &files)).is_some_and(|f| f.playable);
        changed |= t.playable != here;
        t.playable = here
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn own_files_are_read_from_whatever_is_there() {
        // As a file on a disk, which is told by its URI alone.
        let t = read(&json!({"__typename": "LocalTrackResponseWrapper", "data": {"__typename": "LocalTrack",
            "uri": "spotify:local:Vera+Lund:Demos+%26+more:Caf%C3%A9:183"}})).unwrap();
        assert_eq!((t.title.as_str(), t.artist_names.as_str(), t.duration_ms, t.playable), ("Café", "Vera Lund", 183_000, false));
        assert_eq!(t.album.unwrap().name, "Demos & more");
        assert_eq!(t.uri, "spotify:local:Vera+Lund:Demos+%26+more:Caf%C3%A9:183");
        // One that was imported, in a shape that nobody knows, becomes a file like the others.
        let t = read(&json!({"_uri": "spotify:upload:x1", "data": {"__typename": "UploadedAudio", "name": "Demo 7: end",
            "artists": {"items": [{"profile": {"name": "Mira"}}]}, "trackDuration": {"totalMilliseconds": 61_400}}})).unwrap();
        assert_eq!((t.title.as_str(), t.uri.as_str(), t.duration_ms), ("Demo 7: end", "spotify:local:Mira::Demo%207%3A%20end:61", 61_400));
        assert_eq!(of_uri(&t.uri).unwrap().title, t.title);
        // It may also come as a song.
        assert!(read(&json!({"data": {"__typename": "Track", "uri": "spotify:local:A::B:9", "name": "B"}})).is_some());
        for other in [
            json!({"data": {"__typename": "Track", "uri": "spotify:track:a", "name": "A local song"}}),
            json!({"data": {"__typename": "Episode", "uri": "spotify:episode:e", "name": "Ep"}}),
            json!({"data": {"__typename": "Something", "uri": "spotify:thing:1", "name": "New"}}),
            json!({"data": {"__typename": "UploadedAudio", "uri": "spotify:upload:1"}}),
            json!({"data": {"__typename": "NotFound"}, "_uri": "spotify:local:A::B:9"}),
            json!({"data": null}),
            json!(null),
        ] {
            assert!(read(&other).is_none(), "{other}")
        }
        assert!(of_uri("spotify:local:room0").is_none() && of_uri("spotify:local:a:b:c:1:2").is_none());
        assert_eq!(plain_text("100%+%zz%4"), "100% %zz%4");
    }
    #[test]
    fn the_file_of_an_entry_is_found_by_name_and_length() {
        let file = |name: &str, title: &str, artist: &str, duration_ms| LocalFile {
            uri: format!("spotify:local:{name}"),
            path: format!("music/{name}.mp3").into(),
            title: title.into(),
            artist: artist.into(),
            album: String::new(),
            duration_ms,
            playable: true,
            disk: None,
        };
        let mut files = vec![
            file("live", "Harbour Glass", "Vera Lund", 260_000),
            file("take 2", "Harbour Glass", "Vera Lund", 183_700),
            file("copy", "harbour  glass", "Somebody", 183_100),
            file("rain", "Rain", "Vera Lund", 0),
        ];
        let named = |uri: &str, files: &[LocalFile]| find(uri, files).map(|f| f.path.file_stem().unwrap().to_string_lossy().into_owned());
        assert_eq!(named("spotify:local:Vera+Lund::Harbour+Glass:183", &files).as_deref(), Some("take 2"));
        assert_eq!(named("spotify:local:Vera+Lund::Harbour+Glass:259", &files).as_deref(), Some("live"));
        assert_eq!(named("spotify:local:Mira::Harbour+Glass:183", &files).as_deref(), Some("copy"), "imported by a listener");
        assert_eq!(named("spotify:local:Mira::Take+2:184", &files).as_deref(), Some("take 2"), "by the name of the file");
        assert_eq!(named("spotify:local:Vera+Lund::Harbour+Glass:200", &files), None);
        assert_eq!(named("spotify:local:Vera+Lund::Rain:99", &files).as_deref(), Some("rain"), "whose length nobody knows");
        assert_eq!(named("spotify:local:Mira::Rain:99", &files), None);
        files[1].playable = false;
        assert_eq!(named("spotify:local:Vera+Lund::Harbour+Glass:184", &files).as_deref(), Some("copy"));
    }
}
