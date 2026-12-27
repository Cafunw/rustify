//! Records that are announced and not out yet. Spotify gives them a page with an address of its own, which is not
//! that of the album they become.

use crate::catalog::{image_set_from_sources, load_album, parse_artists, parse_track, title_case_kind, ArtistRef, Card, EntityKind, ImageSet, ImageSource, Track};
use crate::client::ApiClient;
use crate::proto::{first_bytes, first_varint, parse_fields};
use crate::{actions, Pathfinder, SpClient, SpotifyError};
use serde_json::{json, Value};

/// The kind of `extended-metadata` that knows both addresses and the moment.
const KIND: u64 = 138;
const PREFIX: &str = "spotify:prerelease:";

/// Whether this is the address of a record that is not out yet.
pub fn is_uri(uri: &str) -> bool {
    uri.strip_prefix(PREFIX).is_some_and(|id| !id.is_empty())
}

#[derive(Clone, Debug, Default)]
pub struct Announced {
    pub uri: String,
    /// The address it has once it is out. Empty while nobody says it.
    pub album: String,
    pub title: String,
    /// "Album", "EP" or "Single".
    pub kind: String,
    pub artists: Vec<ArtistRef>,
    pub art: ImageSet,
    pub color: Option<u32>,
    /// When it comes out, in seconds since 1970, or `None` when only that it comes is known.
    pub at: Option<u64>,
    /// What is known of its songs. Some may be out already.
    pub tracks: Vec<Track>,
    pub copyright: String,
    /// Whether the listener has saved it, where Spotify says so.
    pub saved: Option<bool>,
}
impl Announced {
    pub fn by(&self) -> String {
        self.artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ")
    }
    pub fn card(&self) -> Card {
        let by = self.by();
        Card {
            uri: self.uri.clone(),
            kind: EntityKind::Other,
            title: self.title.clone(),
            subtitle: if by.is_empty() { self.kind.clone() } else { by },
            art: self.art.clone(),
            color: self.color,
            round: false,
            track: None,
        }
    }
    /// Takes over what is only known elsewhere.
    fn filled(mut self, from: Self) -> Self {
        fn text(to: &mut String, from: String) {
            if to.is_empty() {
                *to = from
            }
        }
        text(&mut self.uri, from.uri);
        text(&mut self.album, from.album);
        text(&mut self.title, from.title);
        text(&mut self.kind, from.kind);
        text(&mut self.copyright, from.copyright);
        if self.artists.is_empty() {
            self.artists = from.artists
        }
        if self.art.sources.is_empty() {
            self.art = from.art
        }
        if self.tracks.is_empty() {
            self.tracks = from.tracks
        }
        self.color = self.color.or(from.color);
        self.at = self.at.or(from.at);
        self.saved = self.saved.or(from.saved);
        self
    }
}

/// "2027-01-15T05:00:00Z", also with a zone of its own, in seconds since 1970.
fn instant(iso: &str) -> Option<u64> {
    let number = |from: usize, to: usize| iso.get(from..to)?.parse::<i64>().ok();
    let (y, m, d) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let clock = |at: usize| number(at, at + 2).unwrap_or(0);
    let (hours, minutes, seconds) = (clock(11), clock(14), clock(17));
    let zone = iso.get(19..).and_then(|rest| {
        let at = rest.find(['+', '-'])?;
        let n = |from: usize| rest.get(at + from..at + from + 2)?.parse::<i64>().ok();
        let away = n(1)? * 3_600 + n(4).or_else(|| n(3)).unwrap_or(0) * 60;
        Some(if rest[at..].starts_with('-') { -away } else { away })
    });
    // Days from the civil calendar, counted from March so that the leap day is the last.
    let y = y - i64::from(m <= 2);
    let day = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let days = y * 365 + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) + day - 719_468;
    u64::try_from(days * 86_400 + hours * 3_600 + minutes * 60 + seconds - zone.unwrap_or(0)).ok()
}

/// Artists come as they are in some answers and in a wrapper in others.
fn artists(v: &Value) -> Vec<ArtistRef> {
    let bare: Vec<Value> = v.pointer("/artists/items").and_then(Value::as_array).into_iter().flatten().map(|a| a.get("data").unwrap_or(a).clone()).collect();
    parse_artists(&json!({ "artists": { "items": bare } }))
}
fn song(v: &Value) -> Track {
    let v = v.get("track").or_else(|| v.get("data")).unwrap_or(v);
    let mut t = parse_track(v, "");
    if t.artists.is_empty() {
        t.artists = artists(v);
        t.artist_names = t.artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ")
    }
    // Only one with an address can be played, and only where Spotify says that it can.
    t.playable = !t.uri.is_empty() && v.pointer("/playability/playable").and_then(Value::as_bool) == Some(true);
    t
}
/// One of them, wherever in `v` it is.
pub fn parse_announced(v: &Value) -> Option<Announced> {
    let Some(c) = v.get("preReleaseContent") else {
        return match v {
            Value::Object(all) => all.values().find_map(parse_announced),
            Value::Array(all) => all.iter().find_map(parse_announced),
            _ => None,
        };
    };
    let part = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).unwrap_or_default().trim().to_owned();
    let cover = c.get("coverArt").unwrap_or(&Value::Null);
    Some(Announced {
        uri: part(v, "uri"),
        album: Some(part(c, "uri")).filter(|u| u.starts_with("spotify:album:")).unwrap_or_default(),
        title: part(c, "name"),
        kind: title_case_kind(&part(c, "type")),
        artists: artists(c),
        art: image_set_from_sources(cover),
        color: crate::catalog::deep_color(cover),
        at: v.pointer("/releaseDate/isoString").and_then(Value::as_str).and_then(instant),
        tracks: c.pointer("/tracks/items").and_then(Value::as_array).into_iter().flatten().map(song).collect(),
        copyright: part(c, "copyright"),
        saved: v.get("preSaved").and_then(Value::as_bool),
    })
    .filter(|a| is_uri(&a.uri) && !a.title.is_empty())
}
/// The same from the metadata, which has no songs. The fields are: the address, the moment, and the record with its
/// address, kind, name, artists and pictures.
fn parse_metadata(raw: &[u8], uri: &str) -> Option<Announced> {
    let all = crate::mix::entries(raw).ok()?;
    let fields = parse_fields(all.into_iter().find(|e| e.0 == uri)?.1).ok()?;
    let string = |b: Option<&[u8]>| b.and_then(|b| std::str::from_utf8(b).ok()).unwrap_or_default().to_owned();
    let record = parse_fields(first_bytes(&fields, 3)?).ok()?;
    let each = |n: u32| record.iter().filter(move |f| f.num == n && f.wire == 2).filter_map(|f| parse_fields(f.bytes).ok());
    Some(Announced {
        uri: string(first_bytes(&fields, 1)),
        at: first_bytes(&fields, 2).and_then(|b| parse_fields(b).ok()).and_then(|f| first_varint(&f, 1)).filter(|at| *at > 0),
        album: Some(string(first_bytes(&record, 1))).filter(|u| u.starts_with("spotify:album:")).unwrap_or_default(),
        kind: title_case_kind(&string(first_bytes(&record, 2))),
        title: string(first_bytes(&record, 3)),
        artists: each(4).map(|a| ArtistRef { uri: string(first_bytes(&a, 1)), name: string(first_bytes(&a, 2)) }).filter(|a| !a.name.is_empty()).collect(),
        art: ImageSet {
            sources: each(5)
                .map(|i| ImageSource { url: string(first_bytes(&i, 1)), width: first_varint(&i, 3).map(|n| n as u32), height: first_varint(&i, 4).map(|n| n as u32) })
                .filter(|i| i.url.starts_with("https://"))
                .collect(),
        },
        ..Default::default()
    })
    .filter(|a| is_uri(&a.uri) && !a.title.is_empty())
}

async fn metadata(api: &ApiClient, uri: &str) -> Option<Announced> {
    parse_metadata(&SpClient::new(api.clone()).extended_metadata(&[uri], KIND).await.ok()?, uri)
}
/// What is known of one of them, put together from the page and the metadata. Songs that neither has may be with the
/// album that it becomes.
pub async fn load_announced(api: &ApiClient, uri: &str) -> Result<Announced, SpotifyError> {
    let pf = Pathfinder::new(api.clone());
    let (page, known) = tokio::join!(pf.persisted("albumPreRelease", json!({ "uri": uri })), metadata(api, uri));
    let page = page.map(|v| parse_announced(&v));
    let mut found = match (page, known) {
        (Ok(Some(page)), Some(known)) => page.filled(known),
        (Ok(Some(one)), None) | (_, Some(one)) => one,
        (Err(e), None) => return Err(e),
        (Ok(None), None) => return Err(SpotifyError::Status { status: 404, body: "nothing is known of this pre-release".into() }),
    };
    let ours = async {
        let uris: Vec<String> = [uri, &found.album].into_iter().filter(|u| !u.is_empty()).map(str::to_owned).collect();
        Some(actions::are_in_library(api, &uris).await.ok()?.into_iter().any(|s| s.1))
    };
    let album = async { if found.tracks.is_empty() && !found.album.is_empty() { load_album(&pf, &found.album).await.ok() } else { None } };
    let (saved, album) = tokio::join!(ours, album);
    if let Some(a) = album {
        found = found.filled(Announced { artists: a.artists, art: a.art, color: a.color, tracks: a.tracks, copyright: a.copyright, ..Default::default() })
    }
    found.saved = saved.or(found.saved);
    Ok(found)
}
/// What is known of these by now, and whether they are still saved. One that nobody knows is not in the answer.
pub async fn refresh(api: &ApiClient, uris: &[String]) -> Result<Vec<Announced>, SpotifyError> {
    let raw = SpClient::new(api.clone()).extended_metadata(uris, KIND).await?;
    let mut all: Vec<Announced> = uris.iter().filter_map(|u| parse_metadata(&raw, u)).collect();
    let addresses: Vec<String> = all.iter().flat_map(|a| [&a.uri, &a.album]).filter(|u| !u.is_empty()).cloned().collect();
    if let Ok(saved) = actions::are_in_library(api, &addresses).await {
        for a in &mut all {
            a.saved = Some(saved.iter().any(|(u, on)| *on && (*u == a.uri || *u == a.album)))
        }
    }
    Ok(all)
}
/// Saves it for the day it comes out, or takes that back. Spotify's own programs save the address of the page. Should
/// that not be taken, the album it becomes is saved.
pub async fn pre_save(api: &ApiClient, uri: &str, on: bool) -> Result<(), SpotifyError> {
    let there = |uris: Vec<String>| async move { actions::are_in_library(api, &uris).await.ok().map(|all| all.into_iter().filter(|s| s.1).map(|s| s.0).collect::<Vec<_>>()) };
    let page = vec![uri.to_owned()];
    if on {
        let done = actions::add_to_library(api, &page, None).await;
        if done.is_ok() && there(page).await.is_none_or(|found| !found.is_empty()) {
            return Ok(());
        }
        let Some(album) = metadata(api, uri).await.map(|a| a.album).filter(|a| !a.is_empty()) else {
            return done.and(Err(SpotifyError::Status { status: 200, body: "the pre-release was not saved".into() }));
        };
        actions::add_to_library(api, &[album.clone()], None).await?;
        return match there(vec![album]).await {
            Some(found) if found.is_empty() => Err(SpotifyError::Status { status: 200, body: "the pre-release was not saved".into() }),
            _ => Ok(()),
        };
    }
    let done = actions::remove_from_library(api, &page).await;
    let album = metadata(api, uri).await.map(|a| a.album).filter(|a| !a.is_empty());
    match album {
        Some(album) if there(vec![album.clone()]).await.is_some_and(|found| !found.is_empty()) => actions::remove_from_library(api, &[album]).await,
        _ => done,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{field_bytes, field_string, field_varint};

    #[test]
    fn a_moment_is_read_in_any_zone() {
        assert_eq!(instant("1970-01-02T00:00:00Z"), Some(86_400));
        assert_eq!(instant("2027-01-15T05:00:00Z"), Some(1_799_989_200));
        assert_eq!(instant("2027-01-15T05:00:00.000Z"), instant("2027-01-15T05:00:00Z"));
        assert_eq!(instant("2027-01-15T00:00:00-05:00"), instant("2027-01-15T05:00:00Z"));
        assert_eq!(instant("2027-01-15T07:30:00+0230"), instant("2027-01-15T05:00:00Z"));
        assert_eq!(instant("2028-02-29"), Some(1_835_395_200));
        assert_eq!(instant("2027-13-15T05:00:00Z").or(instant("soon")).or(instant("")), None);
    }
    fn page() -> Value {
        json!({ "data": { "lookup": [{ "__typename": "PreReleaseResponseWrapper", "data": {
            "__typename": "PreRelease", "uri": "spotify:prerelease:one", "preSaved": true, "timezone": "America/New_York",
            "releaseDate": { "isoString": "2027-01-15T05:00:00Z", "precision": "MINUTE" },
            "preReleaseContent": {
                "uri": "spotify:album:two", "name": "Tides", "type": "EP", "copyright": "℗ 2027",
                "coverArt": { "sources": [{ "url": "https://i.scdn.co/image/a", "width": 300, "height": 300 }] },
                "artists": { "items": [{ "data": { "uri": "spotify:artist:v", "profile": { "name": "Vera" } } }] },
                "tracks": { "items": [
                    { "name": "One", "duration": { "totalMilliseconds": 181_000 }, "contentRating": { "label": "EXPLICIT" }, "artists": { "items": [{ "data": { "uri": "spotify:artist:v", "profile": { "name": "Vera" } } }] } },
                    { "track": { "name": "Two", "uri": "spotify:track:t", "playability": { "playable": true } } }
                ] }
            }
        } }] } })
    }
    #[test]
    fn a_page_says_when_and_what() {
        let a = parse_announced(&page()).unwrap();
        assert_eq!((a.uri.as_str(), a.album.as_str(), a.title.as_str(), a.kind.as_str()), ("spotify:prerelease:one", "spotify:album:two", "Tides", "EP"));
        assert_eq!((a.at, a.saved, a.by().as_str()), (Some(1_799_989_200), Some(true), "Vera"));
        assert_eq!(a.tracks.iter().map(|t| (t.title.as_str(), t.duration_ms, t.explicit, t.playable)).collect::<Vec<_>>(), [("One", 181_000, true, false), ("Two", 0, false, true)]);
        assert_eq!((a.tracks[0].artist_names.as_str(), a.card().uri.as_str(), a.card().subtitle.as_str()), ("Vera", "spotify:prerelease:one", "Vera"));
    }
    #[test]
    fn half_an_answer_is_none() {
        assert!(parse_announced(&json!({ "data": { "lookup": [{ "data": { "__typename": "NotFound" } }] } })).is_none());
        assert!(parse_announced(&json!({ "uri": "spotify:prerelease:one", "preReleaseContent": { "type": "ALBUM" } })).is_none());
        assert!(parse_announced(&json!({ "uri": "spotify:album:one", "preReleaseContent": { "name": "Tides" } })).is_none());
        // Without a day it is still announced.
        let a = parse_announced(&json!({ "uri": "spotify:prerelease:one", "releaseDate": null, "preReleaseContent": { "name": "Tides", "artists": null, "coverArt": null } })).unwrap();
        assert!(a.at.is_none() && a.album.is_empty() && a.card().subtitle == "Album");
    }
    #[test]
    fn the_metadata_knows_both_addresses() {
        let mut record = Vec::new();
        field_string(&mut record, 1, "spotify:album:two");
        field_string(&mut record, 2, "ALBUM");
        field_string(&mut record, 3, "Tides");
        let mut by = Vec::new();
        field_string(&mut by, 1, "spotify:artist:v");
        field_string(&mut by, 2, "Vera");
        field_bytes(&mut record, 4, &by);
        let mut image = Vec::new();
        field_string(&mut image, 1, "https://i.scdn.co/image/a");
        field_string(&mut image, 2, "LARGE");
        field_varint(&mut image, 3, 1_280);
        field_bytes(&mut record, 5, &image);
        let mut at = Vec::new();
        field_varint(&mut at, 1, 1_799_989_200);
        let mut value = Vec::new();
        field_string(&mut value, 1, "spotify:prerelease:one");
        field_bytes(&mut value, 2, &at);
        field_bytes(&mut value, 3, &record);
        // Wrapped as every answer with metadata is.
        let mut any = Vec::new();
        field_bytes(&mut any, 2, &value);
        let mut data = Vec::new();
        field_string(&mut data, 2, "spotify:prerelease:one");
        field_bytes(&mut data, 3, &any);
        let mut array = Vec::new();
        field_bytes(&mut array, 3, &data);
        let mut raw = Vec::new();
        field_bytes(&mut raw, 2, &array);

        let known = parse_metadata(&raw, "spotify:prerelease:one").unwrap();
        assert_eq!((known.album.as_str(), known.at, known.by().as_str()), ("spotify:album:two", Some(1_799_989_200), "Vera"));
        assert_eq!(known.art.sources[0].width, Some(1_280));
        assert!(parse_metadata(&raw, "spotify:prerelease:other").is_none());
        // The page goes first, and the metadata fills its gaps.
        let page = parse_announced(&json!({ "uri": "spotify:prerelease:one", "preReleaseContent": { "name": "Tides (Deluxe)", "type": "EP" } })).unwrap();
        let both = page.filled(known);
        assert_eq!((both.title.as_str(), both.kind.as_str(), both.album.as_str(), both.at), ("Tides (Deluxe)", "EP", "spotify:album:two", Some(1_799_989_200)));
    }
}
