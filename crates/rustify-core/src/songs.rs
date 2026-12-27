//! What Spotify knows of many songs at once: who made them, their album with its cover, and their length. A file with
//! what somebody listened to only has names.

use crate::mix::entries;
use crate::proto::{first_bytes, first_varint, parse_fields};
use crate::spclient::id_from_gid;
use crate::{SpClient, SpotifyError};
use std::collections::HashMap;

/// The kind of `extended-metadata` that has all Spotify knows of a song.
const SONG: u64 = 10;
/// Songs per request.
pub const SONG_BATCH: usize = 100;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Song {
    /// The artists and the album, each with its address and its name.
    pub artists: Vec<(String, String)>,
    pub album: (String, String),
    /// The address of the cover. Nothing if there is none.
    pub art: String,
    pub ms: u64,
    /// The number that this recording has all over the world.
    pub isrc: String,
}

/// The width that a cover is best taken in: enough for a list, and not more.
const WIDTH: u64 = 300;

fn text(b: Option<&[u8]>) -> String {
    b.map(|b| String::from_utf8_lossy(b).trim().to_owned()).unwrap_or_default()
}
fn named(kind: &str, b: &[u8]) -> Option<(String, String)> {
    let f = parse_fields(b).ok()?;
    let name = text(first_bytes(&f, 2));
    (!name.is_empty()).then(|| (first_bytes(&f, 1).and_then(id_from_gid).map(|id| format!("spotify:{kind}:{id}")).unwrap_or_default(), name))
}
/// The cover of an album. Its pictures are a list, or a list in a group.
fn cover(album: &[u8]) -> String {
    let Ok(album) = parse_fields(album) else { return String::new() };
    let group = first_bytes(&album, 17).and_then(|g| parse_fields(g).ok()).unwrap_or_default();
    let pictures = group.iter().filter(|f| f.num == 1).chain(album.iter().filter(|f| f.num == 9)).filter(|f| f.wire == 2);
    let all = pictures.filter_map(|f| {
        let f = parse_fields(f.bytes).ok()?;
        let id = first_bytes(&f, 1).filter(|id| (16..=32).contains(&id.len()))?;
        // The sign of a number is in its last bit.
        let width = first_varint(&f, 3).map_or(0, |w| w >> 1);
        Some((width.abs_diff(WIDTH), id))
    });
    let Some((_, id)) = all.min_by_key(|p| p.0) else { return String::new() };
    format!("https://i.scdn.co/image/{}", id.iter().map(|b| format!("{b:02x}")).collect::<String>())
}
fn parse(song: &[u8]) -> Option<Song> {
    let song = parse_fields(song).ok()?;
    let album = first_bytes(&song, 3);
    let number = |f: &[u8]| {
        let f = parse_fields(f).ok()?;
        text(first_bytes(&f, 1)).eq_ignore_ascii_case("isrc").then(|| text(first_bytes(&f, 2)))
    };
    let all = |n: u32| song.iter().filter(move |f| f.num == n && f.wire == 2);
    let artists: Vec<_> = all(4).filter_map(|f| named("artist", f.bytes)).collect();
    if artists.is_empty() && album.is_none() {
        return None;
    }
    Some(Song {
        artists,
        album: album.and_then(|a| named("album", a)).unwrap_or_default(),
        art: album.map(cover).unwrap_or_default(),
        ms: first_varint(&song, 7).map_or(0, |ms| ms >> 1),
        isrc: all(10).find_map(|f| number(f.bytes)).unwrap_or_default().replace('-', "").to_uppercase(),
    })
}

impl SpClient {
    /// What Spotify knows of up to [`SONG_BATCH`] songs, by their addresses. Those that it does not know are left out.
    pub async fn songs(&self, uris: &[String]) -> Result<HashMap<String, Song>, SpotifyError> {
        let raw = self.extended_metadata(uris, SONG).await?;
        Ok(entries(&raw)?.into_iter().filter_map(|(uri, song)| Some((uri, parse(song)?))).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{field_bytes, field_string, field_varint};

    fn message(fields: &[(u32, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        fields.iter().for_each(|(n, b)| field_bytes(&mut out, *n, b));
        out
    }
    fn picture(id: u8, width: u64) -> Vec<u8> {
        let mut out = message(&[(1, &[id; 20])]);
        field_varint(&mut out, 3, width << 1);
        out
    }

    #[test]
    fn a_song_has_its_artists_and_the_cover_that_fits() {
        let zero = "0".repeat(22);
        let group = message(&[(1, &picture(1, 64)), (1, &picture(2, 300)), (1, &picture(3, 640))]);
        let album = message(&[(1, &[0; 16]), (2, b"Salt & Water"), (17, &group)]);
        let artist = |name: &str| message(&[(1, &[0; 16]), (2, name.as_bytes())]);
        let number = |kind: &str, id: &str| message(&[(1, kind.as_bytes()), (2, id.as_bytes())]);
        let mut song = message(&[(2, b"Undertow"), (3, &album), (4, &artist("Vera Lund")), (4, &artist("Night Ferry")), (10, &number("upc", "1")), (10, &number("isrc", "gb-duw-00-00059"))]);
        field_varint(&mut song, 7, 185_000 << 1);
        let got = parse(&song).unwrap();
        assert_eq!(got.artists, [(format!("spotify:artist:{zero}"), "Vera Lund".to_owned()), (format!("spotify:artist:{zero}"), "Night Ferry".to_owned())]);
        assert_eq!(got.album, (format!("spotify:album:{zero}"), "Salt & Water".into()));
        assert_eq!((got.art.as_str(), got.ms, got.isrc.as_str()), (format!("https://i.scdn.co/image/{}", "02".repeat(20)).as_str(), 185_000, "GBDUW0000059"));
        // The pictures can be in the album itself, and all of it can be missing.
        let album = message(&[(2, b"Salt & Water"), (9, &picture(4, 0))]);
        let got = parse(&message(&[(3, &album)])).unwrap();
        assert!(got.art.ends_with(&"04".repeat(20)) && got.album.0.is_empty() && got.artists.is_empty());
        let mut name = Vec::new();
        field_string(&mut name, 2, "Undertow");
        assert_eq!(parse(&name), None);
        assert_eq!(parse(&[0xff]), None);
    }
}
