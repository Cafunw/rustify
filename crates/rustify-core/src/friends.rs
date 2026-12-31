//! What the people a listener follows play, or have played last. Only those who share it are in the answer.
//!
//! The panel of the current Spotify clients reads `POST /listening-activity/v1/feed`,
//! which also says who is listening right now. The older desktop client read
//! `GET /presence-view/v1/buddylist`, which only lists the last finished song of each
//! friend but already carries their names and pictures. There is no official Web API
//! for either. Both are read with the signed-in session's own token.

use crate::catalog::{image_url, load_track, parse_profile_view, ImageSet, ImageSource};
use crate::client::ApiClient;
use crate::error::SpotifyError;
use crate::pathfinder::Pathfinder;
use crate::spclient::SpClient;
use rustify_proto::endpoints::SPCLIENT_BASE;
use serde_json::Value;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How many entries the live feed is asked for.
const FEED_LIMIT: u32 = 100;
/// How many name and song reads run at once on a first load.
const READS: usize = 6;
/// Most names and songs kept between polls.
const KEPT: usize = 512;
/// A name or song that could not be read is not asked for again right away.
const MISS_TTL: Duration = Duration::from_secs(600);

/// Something with an address and a name: a song, who made it, or where it was played from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Named {
    pub uri: String,
    pub name: String,
}
/// The song that somebody plays, or played last.
#[derive(Clone, Debug, Default)]
pub struct Friend {
    pub uri: String,
    pub name: String,
    pub picture: ImageSet,
    /// When they played it, in milliseconds since 1970.
    pub at: u64,
    /// Whether they play it right now. Only the live feed says so.
    pub playing: bool,
    pub song: Named,
    pub artist: Named,
    pub cover: ImageSet,
    /// The playlist, album or artist it was played from. Spotify does not say it for everybody.
    pub from: Option<Named>,
}

impl Friend {
    /// The name in their address.
    pub fn username(&self) -> &str {
        self.uri.strip_prefix("spotify:user:").unwrap_or(&self.uri)
    }
}

/// Why the list could not be read. The panel tells these apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FriendsError {
    /// Spotify refused the session (401/403): this account cannot read the list.
    Unavailable,
    /// No answer, a timeout, or a server error. Trying again later may work.
    Network,
    /// An answer that is not the list.
    BadResponse,
}

impl FriendsError {
    fn of(err: &SpotifyError) -> Self {
        match err {
            SpotifyError::Status { status: 401 | 403, .. } => Self::Unavailable,
            SpotifyError::Status { status, .. } if *status >= 500 || *status == 429 => Self::Network,
            SpotifyError::Http(_) | SpotifyError::MissingToken => Self::Network,
            _ => Self::BadResponse,
        }
    }
    /// Of two failures, the one that says more: a refusal beats the rest.
    fn worse(a: Self, b: Self) -> Self {
        if a == Self::Unavailable || b == Self::Unavailable {
            Self::Unavailable
        } else if a == Self::Network || b == Self::Network {
            Self::Network
        } else {
            Self::BadResponse
        }
    }
}

/// Names and pictures that rarely change, kept between polls so each refresh
/// asks only for the list itself. Only answers are kept, and items that could
/// not be read wait for a while before they are asked for again.
#[derive(Default)]
pub struct FriendsCache(Mutex<Known>);
#[derive(Default)]
struct Known {
    people: HashMap<String, (String, ImageSet)>,
    songs: HashMap<String, Song>,
    /// Addresses of people and songs, and when they could not be read.
    missed: HashMap<String, Instant>,
}
/// What the panel shows of a song.
#[derive(Clone, Default)]
struct Song {
    name: String,
    artist: Named,
    cover: ImageSet,
    album: Option<Named>,
}

impl FriendsCache {
    fn known(&self) -> MutexGuard<'_, Known> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}
impl Known {
    /// Whether to ask for something that is not known yet.
    fn wants(&self, uri: &str) -> bool {
        !self.people.contains_key(uri) && !self.songs.contains_key(uri) && !self.missed.get(uri).is_some_and(|at| at.elapsed() < MISS_TTL)
    }
    fn take(&mut self, read: Read) {
        match read {
            Read::Person(uri, Some(found)) => keep(&mut self.people, uri, found),
            Read::Song(uri, Some(found)) => keep(&mut self.songs, uri, found),
            Read::Person(uri, None) | Read::Song(uri, None) => keep(&mut self.missed, uri, Instant::now()),
        }
    }
}
fn keep<V>(map: &mut HashMap<String, V>, key: String, value: V) {
    if map.len() >= KEPT {
        map.clear();
    }
    map.insert(key, value);
}

fn words(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or_default().trim().to_owned()
}
fn named(v: Option<&Value>) -> Option<Named> {
    let v = v?;
    let found = Named { uri: words(v, "uri"), name: words(v, "name") };
    (!found.uri.is_empty() && !found.name.is_empty()).then_some(found)
}
fn image(v: &Value) -> ImageSet {
    let url = words(v, "imageUrl");
    let source = |url: String| ImageSource { url: image_url(&url).replacen("http://", "https://", 1), width: None, height: None };
    ImageSet { sources: (!url.is_empty()).then(|| source(url)).into_iter().collect() }
}
/// Numbers of 64 bits come as text from some of Spotify's servers.
fn number(v: Option<&Value>) -> u64 {
    v.and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|n| n.max(0.) as u64)).or_else(|| v.as_str()?.parse().ok())).unwrap_or(0)
}
fn friend(v: &Value) -> Option<Friend> {
    let user = v.get("user")?;
    let track = v.get("track")?;
    let uri = words(user, "uri");
    let name = Some(words(user, "name")).filter(|n| !n.is_empty()).or_else(|| Some(uri.strip_prefix("spotify:user:")?.to_owned()))?;
    Some(Friend {
        song: named(Some(track))?,
        artist: named(track.get("artist")).unwrap_or_default(),
        cover: image(track),
        // Somebody who plays an album has it in both places, and then its name says enough.
        from: named(track.get("context")).or_else(|| named(track.get("album"))),
        picture: image(user),
        at: number(v.get("timestamp")),
        playing: false,
        name,
        uri,
    })
    .filter(|f| !f.uri.is_empty())
}
/// Everybody once with their latest song. Those who listen now come first, then the latest.
fn once_each(mut all: Vec<Friend>) -> Vec<Friend> {
    all.sort_by_key(|f| Reverse(f.at));
    let mut seen = HashSet::new();
    all.retain(|f| seen.insert(f.uri.clone()));
    all.sort_by_key(|f| Reverse((f.playing, f.at)));
    all
}
/// Everybody in the older list, the latest first, or `None` when it is another answer than the one that is known.
pub fn parse_friends(v: &Value) -> Option<Vec<Friend>> {
    Some(once_each(v.get("friends")?.as_array()?.iter().filter_map(friend).collect()))
}

/// Milliseconds since the epoch of an ISO 8601 time such as `2026-10-14T17:30:00.123Z`
/// or `2026-10-14T19:30:00+02:00`.
pub fn parse_iso_ms(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || (b[10] != b'T' && b[10] != b' ') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let num = |from: usize, len: usize| {
        let digits = &b[from..from + len];
        if !digits.iter().all(u8::is_ascii_digit) { return None }
        std::str::from_utf8(digits).ok()?.parse::<i64>().ok()
    };
    let (y, m, d) = (num(0, 4)?, num(5, 2)?, num(8, 2)?);
    let (hh, mm, ss) = (num(11, 2)?, num(14, 2)?, num(17, 2)?);
    let last = match m {
        2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    if !(1..=last).contains(&d) || hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    let mut rest = &s[19..];
    let mut millis = 0;
    if let Some(frac) = rest.strip_prefix('.') {
        let digits: String = frac.chars().take_while(char::is_ascii_digit).collect();
        if digits.is_empty() {
            return None;
        }
        let mut ms = digits.chars().take(3).collect::<String>();
        while ms.len() < 3 {
            ms.push('0');
        }
        millis = ms.parse::<i64>().ok()?;
        rest = &frac[digits.len()..];
    }
    let offset = match rest.as_bytes().first() {
        None => 0,
        Some(b'Z' | b'z') if rest.len() == 1 => 0,
        Some(sign @ (b'+' | b'-')) => {
            let t = &rest[1..];
            let (h, m) = match t.len() {
                5 if t.as_bytes()[2] == b':' => (t[..2].parse::<i64>().ok()?, t[3..].parse::<i64>().ok()?),
                4 => (t.get(..2)?.parse::<i64>().ok()?, t.get(2..)?.parse::<i64>().ok()?),
                2 => (t.parse::<i64>().ok()?, 0),
                _ => return None,
            };
            if !(0..24).contains(&h) || !(0..60).contains(&m) { return None }
            let secs = h * 3600 + m * 60;
            if *sign == b'+' { secs } else { -secs }
        }
        _ => return None,
    };
    let secs = days_from_civil(y, m, d) * 86_400 + hh * 3_600 + mm * 60 + ss - offset;
    Some(secs * 1000 + millis)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Reads the live feed, which has addresses only. An answer without its list fails rather than pass for nobody listening.
fn parse_feed(json: &Value) -> Option<Vec<Friend>> {
    let entry = |item: &Value| {
        let entity = item.get("userEntity").or_else(|| item.get("followEntity"))?;
        let activity = entity.get("activity")?;
        let (uri, song) = (words(entity, "uri"), words(activity, "entityUri"));
        if !uri.starts_with("spotify:user:") || !song.starts_with("spotify:track:") {
            return None;
        }
        let at = match activity.get("timestamp")? {
            Value::String(s) => parse_iso_ms(s).or_else(|| s.parse().ok())?,
            Value::Number(n) => n.as_i64()?,
            _ => return None,
        };
        Some(Friend {
            uri,
            at: at.max(0) as u64,
            playing: activity.get("isPlaying").and_then(Value::as_bool).unwrap_or(false),
            song: Named { uri: song, name: String::new() },
            ..Default::default()
        })
    };
    Some(once_each(json.get("entities")?.as_array()?.iter().filter_map(entry).collect()))
}

async fn feed(sp: &SpClient) -> Result<Vec<u8>, SpotifyError> {
    let body = serde_json::json!({ "unused": true, "resultLimit": FEED_LIMIT }).to_string();
    let client_token = sp.client_token_cached().await.ok();
    let mut headers = vec![("Accept", "application/json"), ("Content-Type", "application/json")];
    if let Some(token) = client_token.as_deref() {
        headers.push(("client-token", token));
    }
    // No query parameters: the feed answers 404 when metrics and salt are added.
    sp.api()
        .post_bytes_with_headers(&format!("{SPCLIENT_BASE}/listening-activity/v1/feed"), body.into_bytes(), &headers)
        .await
}
fn read_with(answer: Result<Vec<u8>, SpotifyError>, parse: impl Fn(&Value) -> Option<Vec<Friend>>) -> Result<Vec<Friend>, FriendsError> {
    let bytes = answer.map_err(|e| FriendsError::of(&e))?;
    serde_json::from_slice(&bytes).ok().and_then(|v| parse(&v)).ok_or(FriendsError::BadResponse)
}

/// Reads what friends are listening to, with the live feed and, when that does not answer, the older
/// buddy list.
pub async fn load(api: &ApiClient, cache: &FriendsCache) -> Result<Vec<Friend>, FriendsError> {
    let sp = SpClient::new(api.clone());
    match read_with(feed(&sp).await, parse_feed) {
        Ok(all) => Ok(named_by(api, &sp, cache, all).await),
        Err(first) => {
            let url = format!("{SPCLIENT_BASE}/presence-view/v1/buddylist");
            read_with(api.get_bytes(&url, "application/json").await, parse_friends).map_err(|e| FriendsError::worse(first, e))
        }
    }
}

enum Read {
    Person(String, Option<(String, ImageSet)>),
    Song(String, Option<Song>),
}
/// Fills in the names and pictures that the live feed leaves out.
async fn named_by(api: &ApiClient, sp: &SpClient, cache: &FriendsCache, mut all: Vec<Friend>) -> Vec<Friend> {
    let (people, songs): (HashSet<String>, HashSet<String>) = {
        let known = cache.known();
        let wanted = |uri: &String| known.wants(uri);
        (all.iter().map(|f| f.uri.clone()).filter(wanted).collect(), all.iter().map(|f| f.song.uri.clone()).filter(wanted).collect())
    };
    let limit = Arc::new(tokio::sync::Semaphore::new(READS));
    let mut reads = tokio::task::JoinSet::new();
    for uri in people {
        let (sp, limit) = (sp.clone(), limit.clone());
        reads.spawn(async move {
            let _turn = limit.acquire_owned().await;
            let id = uri.trim_start_matches("spotify:user:");
            let found = sp.profile_view_proto(id, 0, 0, 0).await.ok().and_then(|bytes| parse_profile_view(&bytes).ok());
            Read::Person(uri, found.map(|p| (p.display_name, p.image)))
        });
    }
    let pf = Pathfinder::new(api.clone());
    for uri in songs {
        let (pf, limit) = (pf.clone(), limit.clone());
        reads.spawn(async move {
            let _turn = limit.acquire_owned().await;
            let found = load_track(&pf, &uri).await.ok().filter(|t| !t.title.is_empty() && t.title != "Unknown track");
            let song = found.map(|t| Song {
                artist: Named { uri: t.artists.first().map(|a| a.uri.clone()).unwrap_or_default(), name: t.artist_names },
                album: t.album.map(|a| Named { uri: a.uri, name: a.name }).filter(|a| !a.uri.is_empty() && !a.name.is_empty()),
                name: t.title,
                cover: t.art,
            });
            Read::Song(uri, song)
        });
    }
    while let Some(done) = reads.join_next().await {
        if let Ok(read) = done {
            cache.known().take(read)
        }
    }
    let known = cache.known();
    for f in &mut all {
        let (name, picture) = known.people.get(&f.uri).cloned().unwrap_or_default();
        f.name = if name.is_empty() { f.username().to_owned() } else { name };
        f.picture = picture;
        let song = known.songs.get(&f.song.uri).cloned().unwrap_or_default();
        (f.song.name, f.artist, f.cover, f.from) = (song.name, song.artist, song.cover, song.album);
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn friends_come_with_their_last_song_first() {
        let song = |n: &str| json!({ "uri": format!("spotify:track:{n}"), "name": n, "imageUrl": "http://i.scdn.co/image/c", "album": { "uri": "spotify:album:a", "name": "Album" }, "artist": { "uri": "spotify:artist:b", "name": "Band" }, "context": { "uri": "spotify:playlist:p", "name": "List", "index": 3 } });
        let user = |n: &str| json!({ "uri": format!("spotify:user:{n}"), "name": n.to_uppercase(), "imageUrl": "https://i.scdn.co/image/u" });
        let all = parse_friends(&json!({ "friends": [
            { "timestamp": 1_000, "user": user("ann"), "track": song("Old") },
            { "timestamp": "3000", "user": user("bo"), "track": song("New") },
            { "timestamp": 2_000, "user": user("ann"), "track": song("Newer") },
        ] }))
        .unwrap();
        assert_eq!(all.iter().map(|f| (f.name.as_str(), f.song.name.as_str(), f.at)).collect::<Vec<_>>(), [("BO", "New", 3_000), ("ANN", "Newer", 2_000)]);
        assert_eq!(all[0].username(), "bo");
        assert_eq!(all[0].from, Some(Named { uri: "spotify:playlist:p".into(), name: "List".into() }));
        assert_eq!(all[0].cover.sources[0].url, "https://i.scdn.co/image/c");
    }
    #[test]
    fn a_friend_with_gaps_is_shown_as_far_as_it_goes() {
        let all = parse_friends(&json!({ "friends": [
            // No name, no picture, and a context without a name.
            { "timestamp": 5, "user": { "uri": "spotify:user:cy" }, "track": { "uri": "spotify:track:t", "name": "Song", "album": { "uri": "spotify:album:a", "name": "Album" }, "context": { "uri": "spotify:user:cy:collection" } } },
            // Nothing that can be shown.
            { "timestamp": 6, "user": { "uri": "spotify:user:dee", "name": "Dee" } },
            { "user": { "name": "Nobody" }, "track": { "uri": "spotify:track:t", "name": "Song" } },
            7,
        ] }))
        .unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!((all[0].name.as_str(), all[0].from.as_ref().unwrap().name.as_str()), ("cy", "Album"));
        assert!(all[0].picture.sources.is_empty() && all[0].artist.name.is_empty());
    }
    #[test]
    fn another_answer_is_not_an_empty_list() {
        assert!(parse_friends(&json!({ "friends": [] })).is_some_and(|f| f.is_empty()));
        assert!(parse_friends(&json!({ "error": "no" })).is_none());
        assert!(parse_friends(&json!([])).is_none());
        assert!(parse_friends(&json!({ "friends": {} })).is_none());
    }
    fn feed_fixture() -> Value {
        json!({"entities": [
            {"followEntity": {"uri": "spotify:user:a", "activity": {
                "entityUri": "spotify:track:1", "isPlaying": false,
                "contextUri": "spotify:playlist:p", "timestamp": "2026-10-14T17:00:00Z"}}},
            {"userEntity": {"uri": "spotify:user:b", "activity": {
                "entityUri": "spotify:track:2", "isPlaying": true,
                "timestamp": "2026-10-14T16:30:00Z"}}},
            {"followEntity": {"uri": "spotify:user:a", "activity": {
                "entityUri": "spotify:track:3", "timestamp": "2026-10-14T17:10:00.500Z"}}},
            {"followEntity": {"uri": "spotify:user:c", "activity": {
                "entityUri": "spotify:episode:4", "timestamp": "2026-10-14T17:20:00Z"}}},
            {"followEntity": {"uri": "spotify:user:d", "activity": {
                "entityUri": "spotify:track:5", "isPlaying": true,
                "timestamp": "2026-10-14T15:00:00Z"}}},
            {"artistEntity": {"uri": "spotify:artist:d"}},
        ]})
    }

    #[test]
    fn the_live_feed_keeps_each_friends_latest_song_with_listeners_first() {
        let live = parse_feed(&feed_fixture()).unwrap();
        // b and d are listening now (d earlier than b); a finished later than both.
        assert_eq!(live.iter().map(|f| f.username()).collect::<Vec<_>>(), ["b", "d", "a"]);
        assert_eq!(live[2].song.uri, "spotify:track:3");
        assert!(live[0].playing && live[1].playing && !live[2].playing);
        assert_eq!(live[2].at as i64, parse_iso_ms("2026-10-14T17:10:00Z").unwrap() + 500);
        assert!(parse_feed(&json!({})).is_none(), "an answer without a list is not an empty list");
        assert!(parse_feed(&json!({ "entities": [] })).is_some_and(|f| f.is_empty()));
    }
    #[test]
    fn what_could_not_be_read_waits() {
        let mut known = Known::default();
        assert!(known.wants("spotify:user:a") && known.wants("spotify:track:1"));
        known.take(Read::Person("spotify:user:a".into(), Some(("Ann".into(), ImageSet::default()))));
        known.take(Read::Song("spotify:track:1".into(), None));
        assert!(!known.wants("spotify:user:a") && !known.wants("spotify:track:1"));
        assert!(known.wants("spotify:track:2"));
    }

    #[test]
    fn iso_times_are_read_with_fractions_and_offsets() {
        let base = parse_iso_ms("2026-10-14T17:00:00Z").unwrap();
        assert_eq!(base, 1_791_997_200_000);
        assert_eq!(parse_iso_ms("2026-10-14T17:00:00.25Z"), Some(base + 250));
        assert_eq!(parse_iso_ms("2026-10-14T19:00:00+02:00"), Some(base));
        assert_eq!(parse_iso_ms("2026-10-14T12:00:00-0500"), Some(base));
        assert_eq!(parse_iso_ms("yesterday"), None);
        assert_eq!(parse_iso_ms("2026-13-14T17:00:00Z"), None);
    }

    #[test]
    fn a_malformed_offset_is_no_time_instead_of_a_panic() {
        // Four bytes, but the second one is a letter of two bytes, so byte 2 is inside it.
        assert_eq!(parse_iso_ms("2026-10-14T17:10:00+1é2"), None);
        assert_eq!(parse_iso_ms("2026-10-14T17:10:00-1é2"), None);
        assert_eq!(parse_iso_ms("2026-10-14T17:10:00+é12"), None);
        assert_eq!(parse_iso_ms("2026-10-14T17:10:00+12é"), None);
    }

    #[test]
    fn failures_are_told_apart() {
        let status = |status| SpotifyError::Status { status, body: String::new() };
        assert_eq!(FriendsError::of(&status(401)), FriendsError::Unavailable);
        assert_eq!(FriendsError::of(&status(403)), FriendsError::Unavailable);
        assert_eq!(FriendsError::of(&status(503)), FriendsError::Network);
        assert_eq!(FriendsError::of(&status(429)), FriendsError::Network);
        assert_eq!(FriendsError::of(&status(404)), FriendsError::BadResponse);
        assert_eq!(FriendsError::of(&SpotifyError::MissingToken), FriendsError::Network);
        assert_eq!(FriendsError::worse(FriendsError::BadResponse, FriendsError::Unavailable), FriendsError::Unavailable);
        assert_eq!(FriendsError::worse(FriendsError::BadResponse, FriendsError::Network), FriendsError::Network);
    }
}
