//! What the people a listener follows have played last. Only those who share it are in the answer.

use crate::catalog::{image_url, ImageSet, ImageSource};
use crate::{SpClient, SpotifyError};
use rustify_proto::endpoints::SPCLIENT_BASE;
use serde_json::Value;

/// Something with an address and a name: a song, who made it, or where it was played from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Named {
    pub uri: String,
    pub name: String,
}
/// The last song of somebody.
#[derive(Clone, Debug, Default)]
pub struct Friend {
    pub uri: String,
    pub name: String,
    pub picture: ImageSet,
    /// When they played it, in milliseconds since 1970.
    pub at: u64,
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
        name,
        uri,
    })
    .filter(|f| !f.uri.is_empty())
}
/// Everybody in the answer, the latest first, or `None` when it is another answer than the one that is known.
pub fn parse_friends(v: &Value) -> Option<Vec<Friend>> {
    let mut all: Vec<Friend> = v.get("friends")?.as_array()?.iter().filter_map(friend).collect();
    all.sort_by_key(|f| std::cmp::Reverse(f.at));
    let mut seen = std::collections::HashSet::new();
    all.retain(|f| seen.insert(f.uri.clone()));
    Some(all)
}

impl SpClient {
    /// GET /presence-view/v1/buddylist, as the desktop program does. `None` stands for an answer that nobody
    /// here can read.
    pub async fn friends(&self) -> Result<Option<Vec<Friend>>, SpotifyError> {
        let url = format!("{SPCLIENT_BASE}/presence-view/v1/buddylist");
        Ok(parse_friends(&self.api.get_json(&url).await?))
    }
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
}
