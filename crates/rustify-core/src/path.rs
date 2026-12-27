//! A way from one song to another. What lies between them comes from the radios that Spotify has of both, and of the
//! songs in those that are closest to the other side. Tempo, key and tags say in which order it is a way: each song
//! is a small step from the one before it, and all of them together go from the first to the last.

use crate::catalog::{load_playlist, Track};
use crate::mix::{Tempo, TEMPO_BATCH};
use crate::moods::TAG_BATCH;
use crate::{SpClient, SpotifyError};
use std::collections::{HashMap, HashSet};
use std::future::Future;

/// Where the songs come from.
pub trait Guide: Sync {
    /// What Spotify plays after this song or artist.
    fn radio(&self, seed: &str) -> impl Future<Output = Result<Vec<Track>, SpotifyError>> + Send;
    /// What is known of the tempo and the key of these songs.
    fn tempos(&self, uris: &[String]) -> impl Future<Output = HashMap<String, Tempo>> + Send;
    fn tags(&self, uris: &[String]) -> impl Future<Output = HashMap<String, Vec<String>>> + Send;
}
impl Guide for SpClient {
    async fn radio(&self, seed: &str) -> Result<Vec<Track>, SpotifyError> {
        let list = self.radio_playlist(seed).await?;
        Ok(load_playlist(self, self.api(), &list).await?.tracks)
    }
    async fn tempos(&self, uris: &[String]) -> HashMap<String, Tempo> {
        let mut all = HashMap::new();
        for part in uris.chunks(TEMPO_BATCH) {
            all.extend(SpClient::tempos(self, part).await.unwrap_or_default())
        }
        all
    }
    async fn tags(&self, uris: &[String]) -> HashMap<String, Vec<String>> {
        let mut all = HashMap::new();
        for part in uris.chunks(TAG_BATCH) {
            all.extend(SpClient::tags(self, part).await.unwrap_or_default())
        }
        all
    }
}

/// A song that the way can go over.
#[derive(Clone, Debug, Default)]
pub struct Stop {
    pub track: Track,
    pub tempo: Option<Tempo>,
    pub tags: Vec<String>,
    /// Where it is between the first song and the last, from 0 to 1.
    side: f32,
}
/// All that was found between two songs.
#[derive(Clone, Debug, Default)]
pub struct Land {
    pub from: Stop,
    pub to: Stop,
    pub between: Vec<Stop>,
    /// How much a tag says. One that almost all of them have says little.
    weight: HashMap<String, f32>,
}

/// The same song on another record has another address.
fn name(t: &Track) -> String {
    let title = t.title.to_lowercase();
    let end = [" (", " - ", " ["].iter().filter_map(|s| title.find(s)).filter(|at| *at > 0).min().unwrap_or(title.len());
    format!("{}\n{}", title[..end].trim(), by(t))
}
fn by(t: &Track) -> String {
    t.artists.first().map_or_else(|| t.artist_names.split(',').next().unwrap_or_default().trim(), |a| &a.name).to_lowercase()
}
/// How far two tempos are apart, in octaves. Twice as fast feels like the same, though not quite.
pub(crate) fn tempo_gap(a: f32, b: f32) -> f32 {
    let r = (b / a).log2();
    (r - r.round()).abs() + if r.abs() > 0.5 { 0.25 } else { 0. }
}
/// How badly two places on the Camelot wheel go together, from 0 to 1.
pub(crate) fn key_gap(a: &str, b: &str) -> Option<f32> {
    let read = |k: &str| Some((k.get(..k.len().checked_sub(1)?)?.parse::<i32>().ok().filter(|n| (1..=12).contains(n))?, k.ends_with(['A', 'a'])));
    let ((a, minor), (b, other)) = (read(a)?, read(b)?);
    let hours = (a - b).rem_euclid(12).min((b - a).rem_euclid(12));
    Some(match (hours, minor == other) {
        (0, true) => 0.,
        (0, false) | (1, true) => 0.15,
        (1, false) => 0.4,
        (2, true) => 0.5,
        (n, _) => (0.5 + n as f32 * 0.09).min(1.),
    })
}

impl Land {
    /// How much alike the tags of two songs are, from 0 to 1. Unknown where one of them has none.
    fn like(&self, a: &Stop, b: &Stop) -> Option<f32> {
        if a.tags.is_empty() || b.tags.is_empty() {
            return None;
        }
        let sum = |tags: &mut dyn Iterator<Item = &String>| tags.map(|t| self.weight.get(t).copied().unwrap_or(1.)).sum::<f32>();
        let both = sum(&mut a.tags.iter().filter(|t| b.tags.contains(t)));
        Some(both / (sum(&mut a.tags.iter()) * sum(&mut b.tags.iter())).sqrt().max(1e-6))
    }
    /// How much faster or slower each of `steps` songs is than the one before it, if all steps are the same.
    fn even(&self, steps: usize) -> f32 {
        let all = self.from.tempo.as_ref().zip(self.to.tempo.as_ref()).map_or(0., |(a, b)| (a.bpm / b.bpm).log2().abs());
        (all / (steps + 1) as f32).max(0.06)
    }
    /// How large the step from one song to the next is, next to an `even` one.
    fn step(&self, a: &Stop, b: &Stop, even: f32) -> f32 {
        // What is not known is taken for something in between.
        let (mut tempo, mut key) = (0.35, 0.5);
        if let (Some(a), Some(b)) = (&a.tempo, &b.tempo) {
            // Two small steps are better than a large one.
            let gap = tempo_gap(a.bpm, b.bpm);
            tempo = gap * 2. + (0.25 * (gap / even).powi(2)).min(4.);
            key = key_gap(&a.key, &b.key).unwrap_or(key)
        }
        tempo + 0.55 * key + 1.1 * (1. - self.like(a, b).unwrap_or(0.35))
    }
    /// How far a song is from one of the two ends.
    fn far(&self, s: &Stop, end: &Stop) -> f32 {
        let tempo = s.tempo.as_ref().zip(end.tempo.as_ref()).map_or(0.3, |(a, b)| (a.bpm / b.bpm).log2().abs());
        tempo + 1.5 * (1. - self.like(s, end).unwrap_or(0.35))
    }
    /// How badly a song fits at `at` between the first and the last.
    fn place(&self, s: &Stop, at: f32) -> f32 {
        let mut cost = 30. * (s.side - at).powi(2);
        if let (Some(a), Some(b), Some(s)) = (&self.from.tempo, &self.to.tempo, &s.tempo) {
            cost += (tempo_gap(a.bpm * (b.bpm / a.bpm).powf(at), s.bpm) * 5.).min(2.)
        }
        cost
    }
    /// What two songs next to each other have in common, if that says anything.
    pub fn bond<'a>(&self, a: &Stop, b: &'a Stop) -> Option<&'a str> {
        let shared = b.tags.iter().filter(|t| a.tags.contains(t));
        shared.max_by(|x, y| self.weight.get(*x).unwrap_or(&0.).total_cmp(self.weight.get(*y).unwrap_or(&0.))).map(String::as_str)
    }
    /// The way with `steps` songs between the first and the last, or as many as there are. No song and hardly an
    /// artist comes twice, and none of those that are `not` wanted.
    pub fn walk(&self, steps: usize, not: &HashSet<usize>) -> Vec<usize> {
        let wanted: Vec<usize> = (0..self.between.len()).filter(|n| !not.contains(n)).collect();
        let steps = steps.min(wanted.len());
        let way = (0..3).find_map(|loose| self.best(&wanted, steps, loose)).unwrap_or_default();
        way.into_iter().map(|n| wanted[n]).collect()
    }
    fn best(&self, wanted: &[usize], steps: usize, loose: usize) -> Option<Vec<usize>> {
        let all: Vec<&Stop> = wanted.iter().map(|n| &self.between[*n]).collect();
        let len = all.len();
        let even = self.even(steps);
        let who: Vec<String> = all.iter().map(|s| by(&s.track)).collect();
        let (first, last) = (by(&self.from.track), by(&self.to.track));
        let step: Vec<f32> = (0..len * len).map(|n| if n / len == n % len { 0. } else { self.step(all[n / len], all[n % len], even) }).collect();
        // For each place and song the best way that ends there: how long it is, and the song before.
        let mut ways: Vec<Vec<(f32, usize)>> = Vec::with_capacity(steps);
        for n in 0..steps {
            let at = (n + 1) as f32 / (steps + 1) as f32;
            let free = |song: usize, mut before: usize| {
                let mut same = 0;
                for back in 0..n {
                    if before == song {
                        return false;
                    }
                    if who[before] == who[song] {
                        same += 1;
                        if loose < 2 && back < 2 || loose == 0 && same == 2 {
                            return false;
                        }
                    }
                    before = ways[n - 1 - back][before].1
                }
                true
            };
            let row = (0..len).map(|song| {
                let here = self.place(all[song], at) + if n + 1 == steps { self.step(all[song], &self.to, even) } else { 0. };
                if loose < 2 && (n < 2 && who[song] == first || n + 2 >= steps && who[song] == last) {
                    return (f32::INFINITY, 0);
                }
                if n == 0 {
                    return (here + self.step(&self.from, all[song], even), 0);
                }
                let mut best = (f32::INFINITY, 0);
                for before in 0..len {
                    let cost = ways[n - 1][before].0 + step[before * len + song] + here;
                    if cost < best.0 && free(song, before) {
                        best = (cost, before)
                    }
                }
                best
            });
            let row = row.collect();
            ways.push(row)
        }
        let Some(end) = ways.last() else { return Some(Vec::new()) };
        let mut at = (0..len).min_by(|a, b| end[*a].0.total_cmp(&end[*b].0)).filter(|n| end[*n].0.is_finite())?;
        let mut way = vec![at];
        for row in ways.iter().skip(1).rev() {
            at = row[at].1;
            way.push(at)
        }
        way.reverse();
        Some(way)
    }
    /// The next best song for the place `at` of a way, none of those that are `not` wanted there.
    pub fn instead(&self, way: &[usize], at: usize, not: &HashSet<usize>) -> Option<usize> {
        let before = at.checked_sub(1).map_or(&self.from, |n| &self.between[way[n]]);
        let after = way.get(at + 1).map_or(&self.to, |n| &self.between[*n]);
        let names = [by(&before.track), by(&after.track)];
        let where_ = (at + 1) as f32 / (way.len() + 1) as f32;
        let even = self.even(way.len());
        let cost = |n: &usize| {
            let s = &self.between[*n];
            let again = if names.contains(&by(&s.track)) { 2. } else { 0. };
            self.place(s, where_) + self.step(before, s, even) + self.step(s, after, even) + again
        };
        (0..self.between.len()).filter(|n| !way.contains(n) && !not.contains(n)).min_by(|a, b| cost(a).total_cmp(&cost(b)))
    }
    fn weigh(&mut self) {
        let mut count: HashMap<&String, usize> = HashMap::new();
        let all = || self.between.iter().chain([&self.from, &self.to]);
        for tag in all().flat_map(|s| &s.tags) {
            *count.entry(tag).or_default() += 1
        }
        let songs = all().count() as f32;
        self.weight = count.into_iter().map(|(t, n)| (t.clone(), (1. + songs / n as f32).ln().max(0.1))).collect()
    }
}

/// How far a song from the radio of the first one is on its way. That of its artist is a little further, and those
/// of the songs in between are almost in the middle.
const NEAR: f32 = 0.14;
const NEXT: f32 = 0.28;
const MIDDLE: f32 = 0.44;

/// Songs with the radios they were found in, by how far those are on the way.
struct Found {
    songs: Vec<(Track, Vec<f32>)>,
    known: HashMap<String, usize>,
}
impl Found {
    fn take(&mut self, radio: Vec<Track>, side: f32, fits: &impl Fn(&Track) -> bool) {
        for t in radio.into_iter().filter(|t| t.playable && t.uri.starts_with("spotify:track:") && fits(t)) {
            let len = self.songs.len();
            let at = *self.known.entry(name(&t)).or_insert(len);
            match self.songs.get_mut(at) {
                Some((_, sides)) => sides.push(side),
                None if at == len => self.songs.push((t, vec![side])),
                // One of the two songs themselves.
                None => (),
            }
        }
    }
}

/// Looks for all that lies between two songs. `fits` says which songs may be a part of it, and `told` is called with
/// how many there are so far. Without any, Spotify has no radio for them.
pub async fn explore(guide: &impl Guide, from: &Track, to: &Track, fits: impl Fn(&Track) -> bool + Sync + Send, told: impl Fn(usize) + Sync + Send) -> Result<Land, SpotifyError> {
    let ends = [from, to].map(|t| (name(t), usize::MAX));
    let mut found = Found { songs: Vec::new(), known: ends.into() };
    let artist = |t: &Track| t.artists.first().map(|a| a.uri.clone()).filter(|u| u.starts_with("spotify:artist:"));
    let maybe = |seed: Option<String>| async move {
        match seed {
            Some(seed) => guide.radio(&seed).await,
            None => Ok(Vec::new()),
        }
    };
    let (a, b, c, d) = tokio::join!(guide.radio(&from.uri), guide.radio(&to.uri), maybe(artist(from)), maybe(artist(to)));
    let mut failed = None;
    for (radio, side) in [(a, NEAR), (b, 1. - NEAR), (c, NEXT), (d, 1. - NEXT)] {
        match radio {
            Ok(songs) => found.take(songs, side, &fits),
            Err(e) => failed = Some(e),
        }
    }
    match failed {
        // A song may have no radio. Nothing at all is another matter.
        Some(e) if found.songs.is_empty() => return Err(e),
        _ => told(found.songs.len()),
    }
    let mut land = Land { from: Stop { track: from.clone(), ..Default::default() }, to: Stop { track: to.clone(), side: 1., ..Default::default() }, ..Default::default() };
    let mut known: HashSet<String> = HashSet::new();
    look(guide, &mut land, &found, &mut known).await;

    // The radios of the songs on each side that are the closest to the other one fill the middle.
    let seeds = [0f32, 1.].map(|side| {
        let goal = if side < 0.5 { &land.to } else { &land.from };
        let mut near: Vec<&Stop> = land.between.iter().filter(|s| (s.side - side).abs() < 0.5).collect();
        near.sort_by(|a, b| land.far(a, goal).total_cmp(&land.far(b, goal)));
        let mut seeds: Vec<(String, String)> = Vec::new();
        for s in near {
            let who = by(&s.track);
            if seeds.len() < 2 && who != by(&goal.track) && seeds.iter().all(|(_, w)| *w != who) {
                seeds.push((s.track.uri.clone(), who))
            }
        }
        let mut seeds = seeds.into_iter().map(|s| s.0);
        [seeds.next(), seeds.next()]
    });
    let [[a, b], [c, d]] = seeds;
    let (a, b, c, d) = tokio::join!(maybe(a), maybe(b), maybe(c), maybe(d));
    for (radio, side) in [(a, MIDDLE), (b, MIDDLE), (c, 1. - MIDDLE), (d, 1. - MIDDLE)] {
        found.take(radio.unwrap_or_default(), side, &fits)
    }
    told(found.songs.len());
    look(guide, &mut land, &found, &mut known).await;
    Ok(land)
}
/// Asks for the tempos and tags of the songs that are new, and says where between the two ends each of them is.
async fn look(guide: &impl Guide, land: &mut Land, found: &Found, known: &mut HashSet<String>) {
    let all = [&land.from.track.uri, &land.to.track.uri].into_iter().chain(found.songs.iter().map(|s| &s.0.uri));
    let new: Vec<String> = all.filter(|u| !known.contains(*u)).cloned().collect();
    let (mut tempos, mut tags) = tokio::join!(guide.tempos(&new), guide.tags(&new));
    known.extend(new);
    for s in &mut land.between {
        if let Some(t) = s.tempo.take() {
            tempos.insert(s.track.uri.clone(), t);
        }
        tags.insert(s.track.uri.clone(), std::mem::take(&mut s.tags));
    }
    for s in [&mut land.from, &mut land.to] {
        s.tempo = tempos.remove(&s.track.uri).or(s.tempo.take());
        if let Some(t) = tags.remove(&s.track.uri).filter(|t| !t.is_empty()) {
            s.tags = t
        }
    }
    land.between = found
        .songs
        .iter()
        .map(|(t, sides)| Stop {
            tempo: tempos.remove(&t.uri),
            tags: tags.remove(&t.uri).unwrap_or_default(),
            side: sides.iter().sum::<f32>() / sides.len() as f32,
            track: t.clone(),
        })
        .collect();
    land.weigh();
    // The tags say it more exactly than the radio a song was found in, unless it is like neither of the two.
    let sides: Vec<f32> = land
        .between
        .iter()
        .map(|s| match (land.like(&land.from, s), land.like(s, &land.to)) {
            (Some(a), Some(b)) if a + b > 0.02 => s.side + (b / (a + b) - s.side) * 0.45 * ((a + b) * 2.).min(1.),
            _ => s.side,
        })
        .collect();
    for (s, side) in land.between.iter_mut().zip(sides) {
        s.side = side
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::ArtistRef;

    /// Songs in a row from 0 to 1. Each radio has those around its song, and they change with their place: the tempo
    /// rises, the key goes round, and each tag belongs to a stretch of them.
    struct Row(usize);
    const SONGS: usize = 400;
    fn song(n: usize) -> Track {
        let who = ArtistRef { uri: format!("spotify:artist:{}", n % 90), name: format!("Artist {}", n % 90), ..Default::default() };
        Track { uri: format!("spotify:track:{n}"), title: format!("Song {n}"), artist_names: who.name.clone(), artists: vec![who], playable: true, ..Default::default() }
    }
    fn number(uri: &str) -> usize {
        uri.rsplit(':').next().unwrap().parse().unwrap()
    }
    impl Guide for Row {
        async fn radio(&self, seed: &str) -> Result<Vec<Track>, SpotifyError> {
            if seed.contains("artist") {
                return Err(SpotifyError::Status { status: 404, body: String::new() });
            }
            let mid = number(seed);
            Ok((0..50).map(|n| mid + SONGS + (n * 2) * self.0 / 50 - self.0).filter(|n| (SONGS..SONGS * 2).contains(n)).map(|n| song(n - SONGS)).collect())
        }
        async fn tempos(&self, uris: &[String]) -> HashMap<String, Tempo> {
            let of = |n: usize| Tempo { bpm: 80. + n as f32 * 0.1, key: format!("{}A", n / 34 % 12 + 1), color: None };
            uris.iter().map(|u| (u.clone(), of(number(u)))).collect()
        }
        async fn tags(&self, uris: &[String]) -> HashMap<String, Vec<String>> {
            let of = |n: usize| vec!["music".to_string(), format!("near {}", n / 60), format!("around {}", (n + 30) / 60)];
            uris.iter().map(|u| (u.clone(), of(number(u)))).collect()
        }
    }
    async fn land(from: usize, to: usize) -> Land {
        explore(&Row(90), &song(from), &song(to), |t| number(&t.uri) != 200, |_| ()).await.unwrap()
    }
    #[tokio::test]
    async fn the_way_goes_from_one_song_to_the_other() {
        let land = land(60, 330).await;
        assert!(land.between.len() > 100, "{}", land.between.len());
        for steps in [3, 8, 10, 20] {
            let way = land.walk(steps, &HashSet::new());
            let songs: Vec<usize> = way.iter().map(|n| number(&land.between[*n].track.uri)).collect();
            assert_eq!(songs.len(), steps);
            assert!(songs.iter().all(|n| (20..380).contains(n) && ![60, 330, 200].contains(n)), "{songs:?}");
            assert_eq!(songs.iter().collect::<HashSet<_>>().len(), steps, "no song twice: {songs:?}");
            let who: Vec<usize> = songs.iter().map(|n| n % 90).collect();
            assert!(who.windows(2).all(|w| w[0] != w[1]) && who.iter().all(|a| who.iter().filter(|b| *b == a).count() < 3), "{who:?}");
            // It goes up, and no step is much larger than an even one.
            let all: Vec<f32> = [60].iter().chain(&songs).chain([&330]).map(|n| *n as f32).collect();
            let even = 270. / (steps + 1) as f32;
            assert!(all.windows(2).all(|w| (w[1] - w[0]).abs() < even * 1.3 + 45.), "{steps} steps: {songs:?}");
            assert!(songs[..steps / 2].iter().sum::<usize>() < songs[steps - steps / 2..].iter().sum::<usize>())
        }
        assert_ne!(land.bond(&land.from, &land.from), Some("music"), "not what all of them have");
    }
    #[tokio::test]
    async fn another_song_for_one_step() {
        let land = land(60, 330).await;
        let way = land.walk(8, &HashSet::new());
        let other = land.walk(8, &way.iter().copied().collect());
        assert!(other.len() == 8 && other.iter().all(|n| !way.contains(n)));
        let mut not = HashSet::new();
        for _ in 0..5 {
            let new = land.instead(&way, 3, &not).unwrap();
            assert!(!way.contains(&new) && not.insert(new));
            let n = number(&land.between[new].track.uri);
            assert!((60..330).contains(&n), "{n} fits between its neighbors")
        }
        let all = (0..land.between.len()).collect();
        assert_eq!(land.instead(&way, 0, &all), None)
    }
    #[tokio::test]
    async fn a_few_songs_are_a_short_way_and_none_is_none() {
        struct Few;
        impl Guide for Few {
            async fn radio(&self, seed: &str) -> Result<Vec<Track>, SpotifyError> {
                // The same artist, one song twice under two names, one that cannot be played, and the goal itself.
                let mut all: Vec<Track> = [1, 91, 181, 5].map(song).to_vec();
                all.push(Track { uri: "spotify:track:77".into(), title: "Song 5 (Remastered)".into(), ..song(5) });
                all.push(Track { playable: false, ..song(8) });
                all.push(song(9));
                if seed.contains("track") { Ok(all) } else { Ok(Vec::new()) }
            }
            async fn tempos(&self, _: &[String]) -> HashMap<String, Tempo> {
                HashMap::new()
            }
            async fn tags(&self, _: &[String]) -> HashMap<String, Vec<String>> {
                HashMap::new()
            }
        }
        let land = explore(&Few, &song(3), &song(9), |_| true, |_| ()).await.unwrap();
        assert_eq!(land.between.len(), 4);
        let way = land.walk(20, &HashSet::new());
        assert_eq!((way.len(), way.iter().collect::<HashSet<_>>().len()), (4, 4));
        let empty = Land { between: Vec::new(), ..land };
        assert!(empty.walk(10, &HashSet::new()).is_empty());

        struct Off;
        impl Guide for Off {
            async fn radio(&self, _: &str) -> Result<Vec<Track>, SpotifyError> {
                Err(SpotifyError::Status { status: 503, body: String::new() })
            }
            async fn tempos(&self, _: &[String]) -> HashMap<String, Tempo> {
                HashMap::new()
            }
            async fn tags(&self, _: &[String]) -> HashMap<String, Vec<String>> {
                HashMap::new()
            }
        }
        assert!(explore(&Off, &song(3), &song(9), |_| true, |_| ()).await.is_err())
    }
    #[test]
    fn neighbors_on_the_wheel_go_together() {
        let gap = |a, b| key_gap(a, b).unwrap();
        assert_eq!(gap("8A", "8A"), 0.);
        assert!(gap("8A", "9A") < gap("8A", "9B") && gap("12B", "1B") == gap("8A", "8B") && gap("8A", "10A") < gap("8A", "2A"));
        assert_eq!((key_gap("", "8A"), key_gap("13A", "8A"), key_gap("8A", "é")), (None, None, None));
        assert!(tempo_gap(120., 120.) == 0. && tempo_gap(70., 140.) < tempo_gap(100., 135.) && tempo_gap(100., 104.) < 0.06);
    }
}
