//! Playlists of several people: who is in one, the link that invites others into it, and Blends, which Spotify makes
//! from what several people play. None of it is documented. The addresses and the names in the answers are those that
//! the desktop program works with, and an answer that does not fit is an error here, never a guess.
use crate::catalog::{image_set_from_sources, image_url, ImageSet, ImageSource};
use crate::{ApiClient, Pathfinder, SpClient, SpotifyError};
use reqwest::Method;
use rustify_proto::endpoints::SPCLIENT_BASE;
use serde_json::{json, Value};

/// How long an invitation into a playlist is good for, in milliseconds.
pub const INVITED_FOR: u64 = 7 * 24 * 3_600 * 1_000;

/// What somebody may do with a playlist.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Level {
    #[default]
    Unknown,
    Blocked,
    Viewer,
    Contributor,
    Admin,
}
impl Level {
    fn of(s: &str) -> Self {
        match s.to_ascii_uppercase().trim_start_matches("PERMISSION_LEVEL_") {
            "BLOCKED" => Self::Blocked,
            "VIEWER" => Self::Viewer,
            "CONTRIBUTOR" => Self::Contributor,
            "ADMIN" => Self::Admin,
            _ => Self::Unknown,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Unknown => "UNKNOWN",
            Self::Blocked => "BLOCKED",
            Self::Viewer => "VIEWER",
            Self::Contributor => "CONTRIBUTOR",
            Self::Admin => "ADMIN",
        }
    }
}
/// Somebody who shares a playlist, a Blend or a Jam.
#[derive(Clone, Debug, Default)]
pub struct Person {
    pub username: String,
    pub name: String,
    pub picture: ImageSet,
    /// Whose playlist it is.
    pub owner: bool,
    pub level: Level,
}
/// An invitation into a Blend, before one takes it.
#[derive(Clone, Debug, Default)]
pub struct Blend {
    pub title: String,
    pub about: String,
    pub people: Vec<Person>,
    pub state: BlendState,
    /// The playlist, once there is one.
    pub list: Option<String>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BlendState {
    #[default]
    Open,
    /// The listener is in it already, or has made the invitation.
    Joined,
    Full,
    Gone,
}

/// What a link asks somebody to join.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Invitation {
    /// To work on this playlist, with the secret that allows it.
    List { uri: String, token: String },
    Blend(String),
    /// To listen together.
    Jam(String),
    /// A short link says only after it was looked up where it leads.
    Short(String),
}
/// The invitation in a link, whether it was copied from a browser or comes from Spotify itself.
pub fn invitation(raw: &str) -> Option<Invitation> {
    let raw = raw.trim();
    let plain = |s: &str| (4..=512).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.=~".contains(c));
    let own = |s: &str| plain(s).then(|| s.to_owned());
    if let Some(rest) = raw.strip_prefix("spotify:") {
        let parts: Vec<&str> = rest.split(['?', '#']).next()?.split(':').collect();
        return match parts[..] {
            ["socialsession", token] => own(token).map(Invitation::Jam),
            ["blend", "taste-match", id] | ["blend", id] => own(id).map(Invitation::Blend),
            _ => None,
        };
    }
    let link = raw.strip_prefix("https://").or_else(|| raw.strip_prefix("http://")).unwrap_or(raw);
    if link.contains(char::is_whitespace) {
        return None;
    }
    let (place, asked) = link.split_once('?').map_or((link, ""), |(a, b)| (a, b.split('#').next().unwrap_or("")));
    let mut parts = place.split('#').next()?.trim_end_matches('/').split('/');
    let host = parts.next()?;
    let parts: Vec<&str> = parts.collect();
    match host {
        "spotify.link" | "spotify.app.link" => return (parts.len() == 1 && plain(parts[0])).then(|| Invitation::Short(format!("https://{place}"))),
        "open.spotify.com" => (),
        _ => return None,
    }
    // A language may stand before the rest.
    let parts = match parts[..] {
        [first, ..] if first.starts_with("intl-") => &parts[1..],
        _ => &parts[..],
    };
    match *parts {
        ["socialsession" | "jam", token] => own(token).map(Invitation::Jam),
        ["blend", "taste-match", id] | ["blend", id] => own(id).map(Invitation::Blend),
        ["s", id] => plain(id).then(|| Invitation::Short(format!("https://{place}"))),
        ["playlist", id] => {
            let token = asked.split('&').find_map(|p| p.strip_prefix("pt="))?;
            Some(Invitation::List { uri: format!("spotify:playlist:{}", own(id)?), token: own(token)? })
        }
        _ => None,
    }
}
/// The link that invites into this playlist.
pub fn list_link(uri: &str, token: &str) -> String {
    format!("https://open.spotify.com/playlist/{}?pt={token}", id_of(uri))
}
fn id_of(uri: &str) -> &str {
    uri.rsplit(':').next().unwrap_or(uri)
}

/// The words at the first of these names that has some.
pub(crate) fn words(v: &Value, keys: &[&str]) -> String {
    keys.iter().filter_map(|k| v.get(*k)?.as_str()).map(str::trim).find(|s| !s.is_empty()).unwrap_or_default().to_owned()
}
/// The picture at one of these names: an address, or a list of sizes.
pub(crate) fn picture(v: &Value, keys: &[&str]) -> ImageSet {
    let at = keys.iter().filter_map(|k| v.get(*k)).find(|v| !v.is_null());
    match at {
        Some(Value::String(url)) if !url.trim().is_empty() => {
            ImageSet { sources: vec![ImageSource { url: image_url(url.trim()).replacen("http://", "https://", 1), width: None, height: None }] }
        }
        Some(v) => image_set_from_sources(v),
        None => ImageSet::default(),
    }
}
fn person(v: &Value) -> Option<Person> {
    let user = v.pointer("/user/data").or_else(|| v.get("user")).unwrap_or(v);
    let uri = words(user, &["uri", "link"]);
    let username = Some(words(user, &["username", "id"])).filter(|n| !n.is_empty()).or_else(|| uri.strip_prefix("spotify:user:").map(str::to_owned))?;
    let name = Some(words(user, &["name", "displayName", "display_name"])).filter(|n| !n.is_empty()).unwrap_or_else(|| username.clone());
    Some(Person {
        picture: picture(user, &["avatar", "image_url", "imageUrl", "image", "images"]),
        owner: ["isOwner", "is_owner"].iter().any(|k| v.get(*k).and_then(Value::as_bool) == Some(true)),
        level: Level::of(&words(v, &["permissionLevel", "permission_level"])),
        username,
        name,
    })
}
/// The people that a playlist names, the owner first. Those who only look at it are not part of it.
pub(crate) fn people_in(list: &Value) -> Vec<Person> {
    let Some(all) = list.pointer("/members/items").or_else(|| list.get("members")).and_then(Value::as_array) else { return Vec::new() };
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<Person> = all.iter().filter_map(person).filter(|p| p.owner || !matches!(p.level, Level::Viewer | Level::Blocked)).filter(|p| seen.insert(p.username.clone())).collect();
    out.sort_by_key(|p| !p.owner);
    out
}
/// The same from the list of permissions, which knows the people only by their address.
fn people_by_level(v: &Value) -> Option<Vec<Person>> {
    let all = v.get("memberPermissions").or_else(|| v.get("member_permissions"))?.as_object()?;
    let of = |(username, p): (&String, &Value)| {
        let level = Level::of(&words(p, &["permissionLevel", "permission_level"]));
        matches!(level, Level::Contributor | Level::Admin).then(|| Person { username: username.clone(), name: username.clone(), level, ..Default::default() })
    };
    Some(all.iter().filter_map(of).collect())
}
fn blend(v: &Value) -> Option<Blend> {
    let state = match words(v, &["page_type", "pageType"]).as_str() {
        "PENDING_INVITATION" | "READY_TO_JOIN_EMPTY_BLEND" | "READY_TO_JOIN_ALREADY_CREATED_BLEND" => BlendState::Open,
        "ALREADY_JOINED" => BlendState::Joined,
        "MAX_MEMBERS" => BlendState::Full,
        "DELETED" => BlendState::Gone,
        _ => return None,
    };
    let people = v.get("members").and_then(Value::as_array).into_iter().flatten().filter_map(person).collect();
    let list = Some(words(v, &["playlist_uri", "playlistUri"])).filter(|u| u.starts_with("spotify:playlist:"));
    Some(Blend { title: words(v, &["title"]), about: words(v, &["subtitle"]), people, state, list })
}
/// The first link of Spotify in this answer, wherever it is.
pub(crate) fn link_in(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => s.split_whitespace().find(|w| ["https://open.spotify.com/", "https://spotify.link/", "spotify:"].iter().any(|p| w.starts_with(p))).map(str::to_owned),
        Value::Array(all) => all.iter().find_map(link_in),
        Value::Object(all) => all.values().find_map(link_in),
        _ => None,
    }
}
pub(crate) fn unknown() -> SpotifyError {
    SpotifyError::Status { status: 200, body: "an answer that is not known here".into() }
}
/// Whether Spotify itself said no, or something that nobody here can read. Everything else may work a little later.
pub fn is_refused(e: &SpotifyError) -> bool {
    matches!(e, SpotifyError::Json(_) | SpotifyError::UnknownQuery(_) | SpotifyError::Status { status: 200..=499 | 509, .. })
}

/// Who works on the playlist `uri`. Nobody when Spotify does not say.
pub async fn people(api: &ApiClient, uri: &str) -> Result<Vec<Person>, SpotifyError> {
    let v = Pathfinder::new(api.clone()).web("fetchPlaylist", json!({ "uri": uri, "offset": 0, "limit": 1, "enableWatchFeedEntrypoint": false, "includeEpisodeContentRatingsV2": false })).await?;
    let known = v.pointer("/data/playlistV2").map(people_in).unwrap_or_default();
    if !known.is_empty() {
        return Ok(known);
    }
    let v = SpClient::new(api.clone()).api().get_json(&format!("{}/permission/members", permissions(uri))).await?;
    people_by_level(&v).ok_or_else(unknown)
}
fn permissions(uri: &str) -> String {
    format!("{SPCLIENT_BASE}/playlist-permission/v1/playlist/{}", id_of(uri))
}

impl SpClient {
    /// Makes an invitation into this playlist of the listener, and returns its link.
    pub async fn invite_to_playlist(&self, uri: &str) -> Result<String, SpotifyError> {
        let body = json!({ "permission": { "permissionLevel": Level::Contributor.name() }, "ttlMs": INVITED_FOR });
        let v = self.api.post_json(&format!("{}/permission-grant", permissions(uri)), &body).await?;
        let token = words(&v, &["token"]);
        if token.is_empty() { Err(unknown()) } else { Ok(list_link(uri, &token)) }
    }
    /// Takes an invitation into a playlist of somebody else.
    pub async fn accept_playlist(&self, uri: &str, token: &str) -> Result<(), SpotifyError> {
        let url = format!("{}/permission-grant/token/{token}/claim", permissions(uri));
        self.api.send_json(Method::POST, &url, Some(&json!({}))).await.map(|_| ())
    }
    /// Takes somebody out of a playlist of the listener.
    pub async fn remove_from_playlist(&self, uri: &str, username: &str) -> Result<(), SpotifyError> {
        let url = format!("{}/permission/member/user/{}", permissions(uri), crate::spclient::encode_segment(username));
        // A change names the state that it is about.
        let now = self.api.get_json(&url).await.unwrap_or_default();
        let mut body = json!({ "permissionLevel": Level::Unknown.name() });
        if let Some(revision) = now.get("revision").filter(|r| !r.is_null()) {
            body["revision"] = revision.clone()
        }
        self.api.send_json(Method::POST, &url, Some(&body)).await.map(|_| ())
    }
    /// Makes an invitation into a new Blend, and returns its link.
    pub async fn invite_to_blend(&self) -> Result<String, SpotifyError> {
        let v = self.api.post_json(&format!("{SPCLIENT_BASE}/blend-invitation/v1/generate"), &json!({})).await?;
        v.get("invite").and_then(link_in).or_else(|| link_in(&v)).ok_or_else(unknown)
    }
    pub async fn blend(&self, id: &str) -> Result<Blend, SpotifyError> {
        blend(&self.api.get_json(&format!("{SPCLIENT_BASE}/blend-invitation/v3/view-invitation/{id}")).await?).ok_or_else(unknown)
    }
    /// Joins a Blend, and returns its playlist.
    pub async fn join_blend(&self, id: &str) -> Result<String, SpotifyError> {
        let raw = self.api.send_json(Method::PUT, &format!("{SPCLIENT_BASE}/blend-invitation/v2/join/{id}"), Some(&json!({}))).await?;
        let v: Value = serde_json::from_slice(&raw)?;
        Some(words(&v, &["playlist_uri", "playlistUri"])).filter(|u| u.starts_with("spotify:playlist:")).ok_or_else(unknown)
    }
    /// Where a short link leads.
    pub async fn whole_link(&self, short: &str) -> Result<String, SpotifyError> {
        let v = self.api.post_json(&format!("{SPCLIENT_BASE}/url-dispenser/v1/unshorten-url"), &json!({ "shortlink": short })).await?;
        let of = |key: &str| v.pointer(key).and_then(link_in);
        of("/data/canonicalUrl").or_else(|| of("/canonicalUrl")).or_else(|| link_in(&v)).ok_or_else(unknown)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_say_what_they_invite_to() {
        let list = |id: &str, token: &str| Some(Invitation::List { uri: format!("spotify:playlist:{id}"), token: token.into() });
        assert_eq!(invitation(" https://open.spotify.com/playlist/37i9dQ?si=ab12&pt=0f3a9b "), list("37i9dQ", "0f3a9b"));
        assert_eq!(invitation("https://open.spotify.com/intl-de/playlist/37i9dQ?pt=0f3a9b#x"), list("37i9dQ", "0f3a9b"));
        assert_eq!(invitation(&list_link("spotify:playlist:abcd", "tok-1")), list("abcd", "tok-1"));
        for jam in ["https://open.spotify.com/socialsession/3vYQ7?si=1", "http://open.spotify.com/intl-tr/socialsession/3vYQ7/", "spotify:socialsession:3vYQ7", "open.spotify.com/jam/3vYQ7"] {
            assert_eq!(invitation(jam), Some(Invitation::Jam("3vYQ7".into())), "{jam}");
        }
        for blend in ["https://open.spotify.com/blend/taste-match/7f2c0e", "spotify:blend:taste-match:7f2c0e"] {
            assert_eq!(invitation(blend), Some(Invitation::Blend("7f2c0e".into())), "{blend}");
        }
        assert_eq!(invitation("https://spotify.link/AbCd3f?x=1"), Some(Invitation::Short("https://spotify.link/AbCd3f".into())));
        assert_eq!(invitation("https://open.spotify.com/s/AbCd3f"), Some(Invitation::Short("https://open.spotify.com/s/AbCd3f".into())));
        // Nothing else is one, however it looks.
        for other in ["", "rain", "https://open.spotify.com/playlist/37i9dQ", "https://open.spotify.com/playlist/37i9dQ?pt=", "https://open.spotify.com/playlist/37i9dQ?pt=a/../b", "https://open.spotify.com/track/37i9dQ?pt=0f3a9b", "https://example.com/socialsession/3vYQ7", "https://open.spotify.com.example.com/blend/3vYQ7", "spotify:socialsession:", "https://spotify.link/", "spotify:track:3vYQ7", "look at https://spotify.link/AbCd3f"] {
            assert_eq!(invitation(other), None, "{other}");
        }
    }
    #[test]
    fn the_people_of_a_playlist_are_read() {
        let user = |name: &str| json!({ "data": { "__typename": "User", "name": name, "username": name.to_lowercase(), "uri": format!("spotify:user:{}", name.to_lowercase()), "avatar": { "sources": [{ "url": "https://i.scdn.co/image/a", "width": 64, "height": 64 }] } } });
        let list = json!({ "members": { "totalCount": 5, "items": [
            { "isOwner": false, "permissionLevel": "CONTRIBUTOR", "user": user("Ida") },
            { "isOwner": true, "permissionLevel": "ADMIN", "user": user("Mira") },
            { "isOwner": false, "permissionLevel": "VIEWER", "user": user("Noor") },
            { "isOwner": false, "permissionLevel": "CONTRIBUTOR", "user": user("Ida") },
            { "isOwner": false, "permissionLevel": "CONTRIBUTOR", "user": { "data": { "uri": "spotify:user:lev" } } },
            { "isOwner": false, "permissionLevel": "CONTRIBUTOR", "user": null },
        ] } });
        let people = people_in(&list);
        assert_eq!(people.iter().map(|p| (p.name.as_str(), p.username.as_str(), p.owner)).collect::<Vec<_>>(), [("Mira", "mira", true), ("Ida", "ida", false), ("lev", "lev", false)]);
        assert_eq!(people[1].picture.sources.len(), 1);
        assert_eq!((people[0].level, people[2].level), (Level::Admin, Level::Contributor));
        for other in [json!({}), json!({ "members": 3 }), json!({ "members": { "items": "x" } })] {
            assert!(people_in(&other).is_empty(), "{other}");
        }
        let by_level = people_by_level(&json!({ "memberPermissions": { "ida": { "permissionLevel": "CONTRIBUTOR" }, "noor": { "permissionLevel": "VIEWER" } } })).unwrap();
        assert_eq!(by_level.iter().map(|p| p.username.as_str()).collect::<Vec<_>>(), ["ida"]);
        assert!(people_by_level(&json!({ "members": [] })).is_none());
    }
    #[test]
    fn an_invitation_into_a_blend_is_read() {
        let v = json!({ "page_type": "PENDING_INVITATION", "title": "Join Ida", "subtitle": "One playlist for both of you", "members": [{ "name": "Ida", "username": "ida", "image_url": "http://i.scdn.co/image/a", "hash": 3 }], "playlist_uri": "" });
        let b = blend(&v).unwrap();
        assert_eq!((b.title.as_str(), b.state, b.people.len(), b.list), ("Join Ida", BlendState::Open, 1, None));
        assert_eq!(b.people[0].picture.sources[0].url, "https://i.scdn.co/image/a");
        let joined = blend(&json!({ "page_type": "ALREADY_JOINED", "playlist_uri": "spotify:playlist:a" })).unwrap();
        assert_eq!((joined.state, joined.list.as_deref()), (BlendState::Joined, Some("spotify:playlist:a")));
        assert_eq!(blend(&json!({ "page_type": "MAX_MEMBERS" })).unwrap().state, BlendState::Full);
        assert!(blend(&json!({ "page_type": "SOMETHING_NEW" })).is_none() && blend(&json!([])).is_none());
    }
    #[test]
    fn a_link_is_found_wherever_it_is() {
        for v in [json!({ "invite": "https://open.spotify.com/blend/taste-match/7f2c0e" }), json!({ "a": 1, "b": ["x", "Mira invites you: https://open.spotify.com/blend/taste-match/7f2c0e"] })] {
            assert_eq!(link_in(&v).as_deref(), Some("https://open.spotify.com/blend/taste-match/7f2c0e"), "{v}");
        }
        assert_eq!(link_in(&json!({ "invite": "https://example.com/a" })), None);
        let status = |status| SpotifyError::Status { status, body: String::new() };
        assert!(is_refused(&status(410)) && is_refused(&unknown()) && !is_refused(&SpotifyError::MissingToken) && !is_refused(&status(503)));
    }
}
