//! Which songs were heard on this computer and when, and orders of a list that keep the same ones from coming again
//! and again.
use rustify_core::catalog::Track;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;
/// After this long a song is like one that was never heard.
const FORGOTTEN: u64 = 14 * DAY;
/// How far ahead a song of another artist is looked for.
const AHEAD: usize = 24;

fn hash(what: impl Hash) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    what.hash(&mut h);
    h.finish()
}

/// When each song was heard last. The one on a single and the one on the album are the same song.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Heard(HashMap<u64, u32>);

impl Heard {
    fn key(uri: &str, title: &str, artist: &str) -> u64 {
        if title.is_empty() || artist.is_empty() { hash(uri) } else { hash((title.to_lowercase(), artist.to_lowercase())) }
    }
    /// `artist` is the first one of the song, and `at` in seconds since 1970.
    pub fn note(&mut self, uri: &str, title: &str, artist: &str, at: u64) {
        let last = self.0.entry(Self::key(uri, title, artist)).or_default();
        *last = (*last).max((at / MINUTE) as u32)
    }
    /// Takes over what another record knows.
    pub fn add(&mut self, other: &Self) {
        for (song, at) in &other.0 {
            let last = self.0.entry(*song).or_default();
            *last = (*last).max(*at)
        }
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// How many seconds ago it was heard.
    fn ago(&self, t: &Track, now: u64) -> Option<u64> {
        let artist = t.artists.first().map_or("", |a| a.name.as_str());
        let at = self.0.get(&Self::key(&t.uri, &t.title, artist))?;
        Some(now.saturating_sub(*at as u64 * MINUTE))
    }
}

/// How songs that were heard lately are treated.
#[derive(Clone, Debug)]
pub struct Freshness {
    /// Shuffled, a list begins with what was not heard for a while, and the songs of one artist stand apart.
    pub fewer: bool,
    /// Songs heard within this many days come last. 0 for none.
    pub days: u32,
    pub heard: Arc<Heard>,
}
impl Default for Freshness {
    fn default() -> Self {
        Self { fewer: true, days: 0, heard: Default::default() }
    }
}

impl Freshness {
    /// Whether it was heard within the days the listener wants to be spared from it.
    pub fn too_soon(&self, t: &Track, now: u64) -> bool {
        self.days > 0 && self.heard.ago(t, now).is_some_and(|ago| ago < self.days as u64 * DAY)
    }
    /// From 1 for a song that was heard within the hour to 0 for one that is forgotten. The step from an hour to a
    /// day matters more than the one from a week to the next.
    fn weight(&self, t: &Track, now: u64) -> f32 {
        self.heard.ago(t, now).map_or(0., |ago| {
            let hours = |s: u64| (s as f32 / HOUR as f32).max(1.).ln();
            (1. - hours(ago) / hours(FORGOTTEN)).max(0.)
        })
    }
    /// Whether a shuffled list has songs of the last day that come later than chance would have it.
    pub fn puts_off(&self, tracks: &[Track], now: u64) -> bool {
        self.fewer && !self.heard.is_empty() && tracks.len() > 2 && tracks.iter().any(|t| self.heard.ago(t, now).is_some_and(|ago| ago < DAY))
    }
    /// A random order of the songs at the places `rest`, which come after those at `before`.
    pub fn order(&self, tracks: &[Track], rest: Vec<usize>, before: &[usize], now: u64, mut seed: u64) -> Vec<usize> {
        let mut chance = || {
            // The generator of splitmix, which takes any seed.
            seed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = (seed ^ (seed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
        };
        let mut songs: Vec<(bool, f32, usize)> = rest
            .into_iter()
            .map(|i| {
                let late = if self.fewer { self.weight(&tracks[i], now) } else { 0. };
                (self.too_soon(&tracks[i], now), chance() + late, i)
            })
            .collect();
        songs.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let new = songs.partition_point(|s| !s.0);
        // Songs without an artist have nothing in common.
        let artist = |i: usize| tracks[i].artists.first().filter(|a| !a.name.is_empty()).map_or(i as u64, |a| hash(a.name.to_lowercase()));
        let mut order: Vec<(usize, u64)> = songs.into_iter().map(|s| if self.fewer { (s.2, artist(s.2)) } else { (s.2, 0) }).collect();
        if self.fewer {
            let mut last: Vec<u64> = before.iter().map(|i| artist(*i)).collect();
            for part in [0..new, new..order.len()] {
                spread(&mut order[part.clone()], &last);
                last.extend(order[part].iter().map(|s| s.1))
            }
        }
        order.into_iter().map(|s| s.0).collect()
    }
    /// The place where a list begins that is shuffled from the start, among the songs that `plays` allows.
    pub fn first(&self, tracks: &[Track], now: u64, seed: u64, plays: impl Fn(&Track) -> bool) -> usize {
        let places = (0..tracks.len()).filter(|i| plays(&tracks[*i])).collect();
        self.order(tracks, places, &[], now, seed).first().copied().unwrap_or(0)
    }
    /// Puts songs that come too soon at the end, and leaves all others as they are. The first `keep` stay too.
    pub fn put_last(&self, tracks: Vec<Track>, keep: usize, now: u64) -> Vec<Track> {
        let mut n = 0;
        let (mut all, late): (Vec<_>, Vec<_>) = tracks.into_iter().partition(|t| {
            n += 1;
            n <= keep || !self.too_soon(t, now)
        });
        all.extend(late);
        all
    }
    /// Leaves out songs that come too soon. When that are all of them, they stay, the oldest first.
    pub fn leave_out(&self, mut tracks: Vec<Track>, now: u64) -> Vec<Track> {
        if tracks.iter().all(|t| self.too_soon(t, now)) {
            tracks.sort_by_key(|t| std::cmp::Reverse(self.heard.ago(t, now)))
        } else {
            tracks.retain(|t| !self.too_soon(t, now))
        }
        tracks
    }
}

/// Moves the songs of one artist apart, as far as there are others. `before` are the artists of the songs in front.
fn spread(order: &mut [(usize, u64)], before: &[u64]) {
    let mut last = [before.iter().nth_back(1).copied(), before.last().copied()];
    for n in 0..order.len() {
        let ahead = &order[n..(n + AHEAD).min(order.len())];
        let other = ahead.iter().position(|s| !last.contains(&Some(s.1))).or_else(|| ahead.iter().position(|s| last[1] != Some(s.1)));
        if let Some(at) = other {
            order[n..=n + at].rotate_right(1)
        }
        last = [last[1], Some(order[n].1)]
    }
    // What an artist has too many of has gathered at the end. It goes back to where there is room between others.
    let mut full = HashSet::new();
    for n in 1..order.len() {
        let who = order[n].1;
        if order[n - 1].1 != who || full.contains(&who) {
            continue;
        }
        match (1..n - 1).rev().find(|p| order[p - 1].1 != who && order[*p].1 != who) {
            Some(p) => order[p..=n].rotate_right(1),
            None => _ = full.insert(who),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustify_core::catalog::ArtistRef;

    const NOW: u64 = 1_800_000_000;

    fn song(id: usize, artist: &str) -> Track {
        Track {
            uri: format!("spotify:track:{id}"),
            title: format!("Song {id}"),
            artists: vec![ArtistRef { uri: String::new(), name: artist.into() }],
            playable: true,
            ..Default::default()
        }
    }
    /// Songs of one artist each, of which `ago` says how long ago they were heard.
    fn list(ago: &[Option<u64>]) -> (Vec<Track>, Heard) {
        let songs: Vec<Track> = (0..ago.len()).map(|n| song(n, &format!("Artist {n}"))).collect();
        let mut heard = Heard::default();
        for (t, ago) in songs.iter().zip(ago) {
            if let Some(ago) = ago {
                heard.note(&t.uri, &t.title, &t.artists[0].name, NOW - ago)
            }
        }
        (songs, heard)
    }
    /// The place each song has on average in many orders.
    fn places(f: &Freshness, songs: &[Track]) -> Vec<f32> {
        let mut sum = vec![0.; songs.len()];
        for seed in 0..2000 {
            for (place, i) in f.order(songs, (0..songs.len()).collect(), &[], NOW, seed).into_iter().enumerate() {
                sum[i] += place as f32 / 2000.
            }
        }
        sum
    }

    #[test]
    fn what_was_heard_lately_comes_later() {
        let (songs, heard) = list(&[None, Some(10 * MINUTE), None, Some(DAY), None, Some(20 * DAY), None, Some(4 * DAY)]);
        let f = Freshness { heard: Arc::new(heard), ..Default::default() };
        let at = places(&f, &songs);
        assert!(at[1] > at[3] && at[3] > at[7] && at[7] > at[0], "{at:?}");
        // Forgotten by now, so it is like a new one.
        assert!((at[5] - at[0]).abs() < 0.3, "{at:?}");
        // It never comes before one that was not heard at all.
        for seed in 0..200 {
            let order = f.order(&songs, (0..8).collect(), &[], NOW, seed);
            let place = |n| order.iter().position(|i| *i == n).unwrap();
            assert!(place(1) > place(0) && place(1) > place(5));
            assert!(![1, 6].contains(&f.first(&songs, NOW, seed, |t| t.uri != songs[6].uri)));
        }
        // The standard one does not ask.
        let at = places(&Freshness { fewer: false, ..f }, &songs);
        assert!(at.iter().all(|p| (p - 3.5).abs() < 0.3), "{at:?}");
    }

    #[test]
    fn songs_of_one_artist_stand_apart() {
        let f = Freshness::default();
        let neighbours = |f: &Freshness, songs: &[Track], seed| {
            let order = f.order(songs, (0..songs.len()).collect(), &[], NOW, seed);
            let mut all = order.clone();
            all.sort();
            assert_eq!(all, (0..songs.len()).collect::<Vec<_>>(), "each of them once");
            order.windows(2).filter(|w| songs[w[0]].artists[0].name == songs[w[1]].artists[0].name).count()
        };
        // Half of the list is by one of them, and the others have five songs each.
        let songs: Vec<Track> = (0..60).map(|n| song(n, &if n < 29 { "Many".into() } else { format!("Artist {}", n / 5) })).collect();
        assert!((0..100).all(|seed| neighbours(&f, &songs, seed) == 0));
        assert!((0..100).map(|seed| neighbours(&Freshness { fewer: false, ..Default::default() }, &songs, seed)).sum::<usize>() > 500);
        // With one artist alone there is nothing to do, and nothing breaks.
        let songs: Vec<Track> = (0..500).map(|n| song(n, "Many")).collect();
        assert_eq!(neighbours(&f, &songs, 3), 499);
        // The song that plays counts too.
        let songs: Vec<Track> = (0..6).map(|n| song(n, ["A", "B", "C"][n % 3])).collect();
        for seed in 0..100 {
            let order = f.order(&songs, (1..6).collect(), &[0], NOW, seed);
            assert_ne!(order[0], 3, "{order:?}");
        }
    }

    #[test]
    fn songs_of_the_last_days_go_to_the_end_or_stay_out() {
        let (songs, heard) = list(&[Some(2 * DAY), None, Some(6 * DAY), Some(8 * DAY), None, Some(HOUR)]);
        let f = Freshness { fewer: false, days: 7, heard: Arc::new(heard) };
        for seed in 0..100 {
            let mut order = f.order(&songs, (0..6).collect(), &[], NOW, seed);
            order[..3].sort();
            assert_eq!(order[..3], [1, 3, 4]);
        }
        let names = |ts: Vec<Track>| ts.iter().map(|t| t.uri[14..].to_owned()).collect::<Vec<_>>().join(" ");
        assert_eq!(names(f.put_last(songs.clone(), 0, NOW)), "1 3 4 0 2 5");
        assert_eq!(names(f.put_last(songs.clone(), 1, NOW)), "0 1 3 4 2 5");
        assert_eq!(names(f.leave_out(songs.clone(), NOW)), "1 3 4");
        // A short list is not emptied: what was heard longest ago comes first.
        let old = vec![songs[0].clone(), songs[5].clone(), songs[2].clone()];
        assert_eq!(names(f.leave_out(old, NOW)), "2 0 5");
        assert_eq!(names(f.leave_out(Vec::new(), NOW)), "");
        assert_eq!(names(Freshness { days: 0, ..f }.put_last(songs, 0, NOW)), "0 1 2 3 4 5");
    }

    #[test]
    fn the_song_of_a_single_is_the_one_of_the_album() {
        let mut heard = Heard::default();
        let t = song(1, "Vera Lund");
        heard.note("spotify:track:other", "song 1", "Vera Lund", NOW - HOUR);
        heard.note("spotify:track:other", "song 1", "Vera Lund", NOW - DAY);
        assert_eq!(heard.ago(&t, NOW), Some(HOUR));
        assert_eq!(heard.ago(&song(1, "Somebody else"), NOW), None);
        let mut more = Heard::default();
        more.note("spotify:local:x", "", "", NOW - MINUTE);
        more.add(&heard);
        assert_eq!(more.ago(&t, NOW), Some(HOUR));
        assert_eq!(more.ago(&Track { uri: "spotify:local:x".into(), ..Default::default() }, NOW), Some(MINUTE));
    }
}
