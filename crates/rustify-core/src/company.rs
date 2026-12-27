//! Songs that can be slipped in after another one: close to it, by the same artist, from the same years, or from
//! further away. They come from the radios of Spotify, and what is known of each song says which of them it is.
use crate::catalog::{load_artist, Track};
use crate::mix::Tempo;
use crate::path::{key_gap, tempo_gap, Guide};
use crate::pathfinder::Pathfinder;
use crate::released::RELEASED_BATCH;
use crate::{SpClient, SpotifyError};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::future::Future;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kin {
    /// What Spotify plays after it.
    Near,
    /// By the same artist.
    Artist,
    /// It came out at about the same time.
    Years,
    /// Of another style, at a tempo that still goes with it.
    Far,
}
/// Two songs are of the same time if there are no more years between them.
const YEARS: u32 = 3;
/// How much of its tags a song from further away may share.
const ALIKE: f32 = 0.34;

/// Where all that is known comes from.
pub trait Company: Guide {
    /// The songs of an artist that are played the most.
    fn best_of(&self, artist: &str) -> impl Future<Output = Result<Vec<Track>, SpotifyError>> + Send;
    /// When these songs came out, as days like 20110304.
    fn days(&self, uris: &[String]) -> impl Future<Output = HashMap<String, u32>> + Send;
}
impl Company for SpClient {
    async fn best_of(&self, artist: &str) -> Result<Vec<Track>, SpotifyError> {
        Ok(load_artist(&Pathfinder::new(self.api().clone()), artist).await?.top_tracks)
    }
    async fn days(&self, uris: &[String]) -> HashMap<String, u32> {
        let mut all = HashMap::new();
        for part in uris.chunks(RELEASED_BATCH) {
            all.extend(self.released(part).await.unwrap_or_default())
        }
        all
    }
}

fn artist(t: &Track) -> Option<&str> {
    t.artists.first().map(|a| a.uri.as_str()).filter(|u| u.starts_with("spotify:artist:"))
}
/// The part of their tags that two songs share, from 0 to 1.
fn alike(a: &[String], b: &[String]) -> Option<f32> {
    let both = a.iter().filter(|t| b.iter().any(|o| o.eq_ignore_ascii_case(t))).count() as f32;
    (!a.is_empty() && !b.is_empty()).then(|| both / a.len().min(b.len()) as f32)
}
/// How badly two songs go together one after the other. What is not known is taken for something in between.
fn step(a: Option<&Tempo>, b: Option<&Tempo>) -> f32 {
    match a.zip(b) {
        Some((a, b)) => tempo_gap(a.bpm, b.bpm) * 3. + key_gap(&a.key, &b.key).unwrap_or(0.5) * 0.5,
        None => 1.,
    }
}
fn uris(songs: &[Track]) -> Vec<String> {
    songs.iter().map(|t| t.uri.clone()).collect()
}

/// Songs that can follow `seed` in this way, the best ones first. There may be none.
pub async fn company(from: &impl Company, seed: &Track, how: Kin) -> Result<Vec<Track>, SpotifyError> {
    let mut seen = HashSet::from([seed.uri.clone()]);
    let mut fresh = |songs: Vec<Track>| -> Vec<Track> {
        // The same song on another record.
        let same = |t: &Track| t.title == seed.title && artist(t) == artist(seed);
        songs.into_iter().filter(|t| t.playable && t.uri.starts_with("spotify:track:") && !same(t) && seen.insert(t.uri.clone())).collect()
    };
    match how {
        Kin::Near => Ok(fresh(from.radio(&seed.uri).await?)),
        Kin::Artist => match artist(seed) {
            Some(by) => Ok(fresh(from.best_of(by).await?)),
            None => Ok(Vec::new()),
        },
        Kin::Years => {
            let more = async {
                match artist(seed) {
                    Some(by) => from.radio(by).await.unwrap_or_default(),
                    None => Vec::new(),
                }
            };
            let (near, more) = tokio::join!(from.radio(&seed.uri), more);
            let mut songs = fresh(near?);
            songs.extend(fresh(more));
            let mut asked = uris(&songs);
            asked.push(seed.uri.clone());
            let days = from.days(&asked).await;
            let year = |uri: &str| days.get(uri).map(|d| d / 10_000);
            let Some(then) = year(&seed.uri) else { return Ok(Vec::new()) };
            let mut fits: Vec<(u32, Track)> = songs.into_iter().filter_map(|t| Some((year(&t.uri)?.abs_diff(then), t))).filter(|(apart, _)| *apart <= YEARS).collect();
            fits.sort_by_key(|f| f.0);
            Ok(fits.into_iter().map(|f| f.1).collect())
        }
        Kin::Far => {
            // Two radios away: over the song in the first one that has the least in common.
            let near = fresh(from.radio(&seed.uri).await?);
            let mut asked = uris(&near);
            asked.push(seed.uri.clone());
            let tags = from.tags(&asked).await;
            let of = |all: &HashMap<String, Vec<String>>, uri: &str| all.get(uri).cloned().unwrap_or_default();
            let own = of(&tags, &seed.uri);
            let bridge = near.iter().filter_map(|t| Some((alike(&own, &of(&tags, &t.uri))?, t))).min_by(|a, b| a.0.total_cmp(&b.0));
            let Some((_, bridge)) = bridge else { return Ok(Vec::new()) };
            let mut songs = near.clone();
            songs.extend(fresh(from.radio(&bridge.uri).await.unwrap_or_default()));
            let mut asked = uris(&songs);
            asked.push(seed.uri.clone());
            let (more, tempos) = tokio::join!(from.tags(&asked), from.tempos(&asked));
            let now = tempos.get(&seed.uri);
            let far = songs.into_iter().filter_map(|t| {
                let same = alike(&own, &of(&more, &t.uri)).filter(|a| *a <= ALIKE)?;
                Some((same + step(now, tempos.get(&t.uri)), t))
            });
            let mut far: Vec<(f32, Track)> = far.collect();
            far.sort_by(|a, b| a.0.total_cmp(&b.0));
            Ok(far.into_iter().map(|f| f.1).collect())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::ArtistRef;

    /// Songs from 0 on. The radio of each has the ten after it, one artist has five songs in a row, and each decade
    /// of songs is of one style, came out in one year and is a little faster than the one before.
    struct Line;
    fn song(n: usize) -> Track {
        let who = ArtistRef { uri: format!("spotify:artist:{}", n / 5), name: format!("Artist {}", n / 5) };
        Track { uri: format!("spotify:track:{n}"), title: format!("Song {n}"), artists: vec![who], playable: true, ..Default::default() }
    }
    fn number(uri: &str) -> usize {
        uri.rsplit(':').next().unwrap().parse().unwrap()
    }
    impl Guide for Line {
        async fn radio(&self, seed: &str) -> Result<Vec<Track>, SpotifyError> {
            if number(seed) == 99 {
                return Err(SpotifyError::Status { status: 404, body: String::new() });
            }
            let from = if seed.contains("artist") { number(seed) * 5 } else { number(seed) };
            Ok((from..from + 11).map(song).collect())
        }
        async fn tempos(&self, uris: &[String]) -> HashMap<String, Tempo> {
            uris.iter().map(|u| (u.clone(), Tempo { bpm: 100. + number(u) as f32, key: "8A".into(), color: None })).collect()
        }
        async fn tags(&self, uris: &[String]) -> HashMap<String, Vec<String>> {
            uris.iter().map(|u| (u.clone(), if number(u) == 50 { Vec::new() } else { vec![format!("style {}", number(u) / 10), "indie".into(), format!("mood {}", number(u))] })).collect()
        }
    }
    impl Company for Line {
        async fn best_of(&self, artist: &str) -> Result<Vec<Track>, SpotifyError> {
            Ok((0..5).map(|n| song(number(artist) * 5 + n)).collect())
        }
        async fn days(&self, uris: &[String]) -> HashMap<String, u32> {
            uris.iter().filter(|u| number(u) != 60).map(|u| (u.clone(), (1960 + number(u) as u32 / 10 * 5) * 10_000 + 101)).collect()
        }
    }
    async fn of(n: usize, how: Kin) -> Vec<usize> {
        company(&Line, &song(n), how).await.unwrap().iter().map(|t| number(&t.uri)).collect()
    }

    #[tokio::test]
    async fn each_way_finds_songs_of_its_own() {
        assert_eq!(of(3, Kin::Near).await, (4..14).collect::<Vec<_>>());
        assert_eq!(of(7, Kin::Artist).await, [5, 6, 8, 9]);
        assert_eq!(of(16, Kin::Years).await, [17, 18, 19, 15], "not those of the next five years");
        let far = of(8, Kin::Far).await;
        assert!(far.iter().all(|n| *n >= 10), "of another style: {far:?}");
        assert!(far.len() > 10, "and also from the second radio: {far:?}");
        assert!(far.windows(2).all(|p| p[0] < p[1]), "the closest tempo first: {far:?}");
    }
    #[tokio::test]
    async fn where_nothing_is_known_there_is_nobody() {
        assert!(company(&Line, &song(99), Kin::Near).await.is_err());
        assert!(of(60, Kin::Years).await.is_empty());
        assert!(of(50, Kin::Far).await.is_empty());
        let nobody = Track { artists: Vec::new(), ..song(3) };
        assert!(company(&Line, &nobody, Kin::Artist).await.unwrap().is_empty());
        let again = Track { uri: "spotify:track:77".into(), ..song(4) };
        assert!(company(&Line, &again, Kin::Artist).await.unwrap().iter().all(|t| t.title != "Song 4"), "the same song on another record");
    }
}
