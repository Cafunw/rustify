//! The day songs came out, asked for many of them at once. Lists do not have it.

use crate::mix::entries;
use crate::proto::{first_bytes, first_varint, parse_fields};
use crate::{SpClient, SpotifyError};
use std::collections::HashMap;

/// The kind of `extended-metadata` that has all Spotify knows of a song, and that for an album.
const SONG: u64 = 10;
const ALBUM: u64 = 9;
/// Songs or albums per request.
pub const RELEASED_BATCH: usize = 100;

/// A number of a date, which is stored with its sign in the last bit. Should that ever change, the plain number
/// is taken where only that one makes sense.
fn number(n: u64, sense: std::ops::RangeInclusive<u64>) -> Option<u32> {
    [n >> 1, n].into_iter().enumerate().find(|(k, v)| sense.contains(v) && (*k == 1 || n & 1 == 0)).map(|(_, v)| v as u32)
}
/// The day as 20110304. The month and the day are 0 where only the year is known.
fn parse_day(song: &[u8]) -> Option<u32> {
    album_day(first_bytes(&parse_fields(song).ok()?, 3)?)
}
fn album_day(album: &[u8]) -> Option<u32> {
    let album = parse_fields(album).ok()?;
    let date = parse_fields(first_bytes(&album, 6)?).ok()?;
    let year = number(first_varint(&date, 1)?, 1000..=9999)?;
    let month = first_varint(&date, 2).and_then(|n| number(n, 1..=12)).unwrap_or(0);
    let day = first_varint(&date, 3).filter(|_| month > 0).and_then(|n| number(n, 1..=31)).unwrap_or(0);
    Some(year * 10_000 + month * 100 + day)
}

impl SpClient {
    /// When up to [`RELEASED_BATCH`] songs came out, by URI. Those that nobody knows it of are left out.
    pub async fn released(&self, uris: &[String]) -> Result<HashMap<String, u32>, SpotifyError> {
        let raw = self.extended_metadata(uris, SONG).await?;
        Ok(entries(&raw)?.into_iter().filter_map(|(uri, song)| Some((uri, parse_day(song)?))).collect())
    }
    /// The same for albums.
    pub async fn albums_released(&self, uris: &[String]) -> Result<HashMap<String, u32>, SpotifyError> {
        let raw = self.extended_metadata(uris, ALBUM).await?;
        Ok(entries(&raw)?.into_iter().filter_map(|(uri, album)| Some((uri, album_day(album)?))).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{field_bytes, field_string, field_varint};

    fn song(date: &[(u32, u64)]) -> Vec<u8> {
        let (mut day, mut album, mut song) = (Vec::new(), Vec::new(), Vec::new());
        date.iter().for_each(|(n, value)| field_varint(&mut day, *n, *value));
        field_string(&mut album, 2, "Salt & Water");
        field_bytes(&mut album, 6, &day);
        field_string(&mut song, 2, "Undertow");
        field_bytes(&mut song, 3, &album);
        song
    }

    #[test]
    fn the_day_of_a_release_is_read_and_may_be_only_a_year() {
        // 2011-03-04, with the signs in the last bits.
        assert_eq!(parse_day(&song(&[(1, 4022), (2, 6), (3, 8)])), Some(20110304));
        assert_eq!(parse_day(&song(&[(1, 3996)])), Some(19980000));
        assert_eq!(parse_day(&song(&[(1, 3996), (3, 8)])), Some(19980000), "a day without a month is none");
        assert_eq!(parse_day(&song(&[(1, 2011)])), Some(20110000), "a plain number");
        let whole = song(&[(1, 4022), (2, 6), (3, 8)]);
        assert_eq!(album_day(first_bytes(&parse_fields(&whole).unwrap(), 3).unwrap()), Some(20110304), "an album by itself");
        assert_eq!(parse_day(&song(&[(1, 0)])), None);
        assert_eq!(parse_day(&song(&[])), None);
        assert_eq!(parse_day(&[]), None);
        let mut nameless = Vec::new();
        field_string(&mut nameless, 2, "A song without a record");
        assert_eq!(parse_day(&nameless), None);
    }
}
