//! A Jam: several people listen together and add songs to one queue, which plays on the device of the one who began
//! it. None of it is documented. The addresses and the names in the answers are those that the desktop program works
//! with, and an answer that does not fit is an error here, never a guess.
use crate::catalog::ImageSet;
use crate::sharing::{is_refused, picture, unknown, words};
use crate::{ApiClient, SpotifyError};
use reqwest::Method;
use rustify_proto::endpoints::SPCLIENT_BASE;
use serde_json::{json, Value};

/// How many may be in one when Spotify does not say.
const ROOM: usize = 32;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub picture: ImageSet,
    /// Whether this is the listener.
    pub me: bool,
    /// Whether they began it.
    pub host: bool,
    /// When they came, in milliseconds.
    pub came: u64,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    pub id: String,
    /// What a link into it ends with.
    pub token: String,
    /// The host first, then in the order in which they came.
    pub people: Vec<Member>,
    /// Whether the listener is the host.
    pub mine: bool,
    /// Whether guests can only add songs, and not change what plays.
    pub add_only: bool,
    /// How many may be in it.
    pub room: usize,
    /// The name of the device that it plays on.
    pub device: String,
    /// When Spotify wrote this, in milliseconds.
    pub at: u64,
    pub can_invite: bool,
    pub can_remove: bool,
}
impl Session {
    pub fn host(&self) -> Option<&Member> {
        self.people.iter().find(|p| p.host)
    }
    /// The link that lets others in.
    pub fn link(&self) -> Option<String> {
        (!self.token.is_empty() && self.can_invite).then(|| link(&self.token))
    }
    pub fn is_full(&self) -> bool {
        self.people.len() >= self.room
    }
    /// Who is in this one and not in the `other`, apart from the listener.
    pub fn more_than<'a>(&'a self, other: &Self) -> Vec<&'a Member> {
        self.people.iter().filter(|p| !p.me && !other.people.iter().any(|o| o.id == p.id)).collect()
    }
}
pub fn link(token: &str) -> String {
    format!("https://open.spotify.com/socialsession/{token}")
}

/// Why something did not work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// Spotify could not be reached.
    Away,
    /// It said no, or something that nobody here can read.
    Refused,
    /// Only somebody with Premium may do this.
    Premium,
    Full,
    /// There is no such Jam any more.
    Over,
}
impl Trouble {
    pub fn of(e: &SpotifyError) -> Self {
        match e {
            SpotifyError::Status { body, .. } if ["TOO_MANY_PARTICIPANTS", "SESSION_FULL"].iter().any(|w| body.contains(w)) => Self::Full,
            SpotifyError::Status { status: 400..=499, body } if ["FREE_USER", "PREMIUM"].iter().any(|w| body.contains(w)) => Self::Premium,
            SpotifyError::Status { status: 404 | 410, .. } => Self::Over,
            e if is_refused(e) => Self::Refused,
            _ => Self::Away,
        }
    }
}

fn value<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().filter_map(|k| v.get(*k)).find(|v| !v.is_null())
}
fn is(v: &Value, keys: &[&str]) -> Option<bool> {
    value(v, keys)?.as_bool()
}
/// A number, which may be written as words.
fn number(v: &Value, keys: &[&str]) -> Option<u64> {
    let v = value(v, keys)?;
    v.as_u64().or_else(|| v.as_f64().filter(|n| *n >= 0.).map(|n| n as u64)).or_else(|| v.as_str()?.trim().parse().ok())
}
fn member(v: &Value, owner: &str) -> Option<Member> {
    let username = words(v, &["username"]);
    let id = Some(words(v, &["id", "member_id", "memberId"])).filter(|i| !i.is_empty()).unwrap_or_else(|| username.clone());
    if id.is_empty() {
        return None;
    }
    let host = !owner.is_empty() && (id == owner || username == owner);
    // The address of an account is no name. Whoever has none is somebody.
    let name = words(v, &["display_name", "displayName", "name"]);
    let picture = picture(v, &["large_image_url", "largeImageUrl", "image_url", "imageUrl"]);
    Some(Member { name, picture, host, me: is(v, &["is_current_user", "isCurrentUser"]) == Some(true), came: number(v, &["joined_timestamp", "joinedTimestamp"]).unwrap_or(0), id })
}
/// Reads a Jam. An invitation into one may leave out its id, which `whole` does not allow.
fn read(v: &Value, whole: bool) -> Option<Session> {
    let v = value(v, &["session"]).unwrap_or(v);
    let id = words(v, &["session_id", "sessionId"]);
    let owner = words(v, &["session_owner_id", "sessionOwnerId"]);
    let uri = words(v, &["join_session_uri", "joinSessionUri"]);
    let mut token = words(v, &["join_session_token", "joinSessionToken"]);
    if token.is_empty() {
        token = uri.strip_prefix("spotify:socialsession:").unwrap_or_default().into()
    }
    let mut people: Vec<Member> = value(v, &["session_members", "sessionMembers"]).and_then(Value::as_array).into_iter().flatten().filter_map(|m| member(m, &owner)).collect();
    if whole && id.is_empty() || !whole && people.is_empty() && token.is_empty() {
        return None;
    }
    let mut seen = std::collections::HashSet::new();
    people.retain(|p| seen.insert(p.id.clone()));
    people.sort_by_key(|p| (!p.host, p.came));
    let mine = is(v, &["is_session_owner", "isSessionOwner"]).unwrap_or_else(|| people.iter().any(|p| p.me && p.host));
    let can = |key: [&str; 2]| value(v, &["user_capabilities", "userCapabilities"]).and_then(|c| is(c, &key));
    let device = value(v, &["host_device_info", "hostDeviceInfo"]).map(|d| words(d, &["device_name", "deviceName"])).unwrap_or_default();
    Some(Session {
        id,
        token,
        people,
        mine,
        add_only: is(v, &["queue_only_mode", "queueOnlyMode"]).unwrap_or(false),
        room: number(v, &["maxMemberCount", "max_member_count"]).filter(|n| *n > 0).map_or(ROOM, |n| n as usize),
        device,
        at: number(v, &["timestamp"]).unwrap_or(0),
        can_invite: can(["invite", "canInvite"]).unwrap_or(true),
        can_remove: mine && can(["remove_participants", "removeParticipants"]).unwrap_or(true),
    })
}
/// The Jam in an answer. One that nobody has begun yet is none.
fn session(v: &Value) -> Option<Session> {
    let inner = value(v, &["session"]).unwrap_or(v);
    if is(inner, &["active"]) == Some(false) {
        return None;
    }
    read(v, true)
}

/// What Spotify says by itself about the Jam that the listener is in.
#[derive(Clone, Debug, PartialEq)]
pub enum Push {
    Now(Box<Session>),
    /// The host has ended it.
    Over,
    /// The listener is out of it, on this device or another one.
    Left,
    /// The host has taken the listener out.
    Removed,
    /// Something happened, and only a question tells what is now.
    Ask,
}
pub fn push(v: &Value) -> Option<Push> {
    let why = words(v, &["reason"]).to_ascii_uppercase();
    Some(match why.as_str() {
        "SESSION_DELETED" => Push::Over,
        "YOU_LEFT" => Push::Left,
        "YOU_WERE_KICKED" => Push::Removed,
        _ => match session(v) {
            Some(s) => Push::Now(Box::new(s)),
            None if why.is_empty() => return None,
            None => Push::Ask,
        },
    })
}

/// Asks Spotify about Jams, as the device that it knows Rustify by.
#[derive(Clone)]
pub struct Line {
    pub api: ApiClient,
    /// The id of this device in Spotify Connect.
    pub device: String,
    /// The link over which Spotify tells it news. Without it the answers are about no device at all.
    pub connection: String,
}
impl Line {
    async fn ask(&self, method: Method, path: &str, body: Option<Value>) -> Result<Value, SpotifyError> {
        let headers = [("Accept", "application/json"), ("X-Spotify-Connection-Id", self.connection.as_str())];
        let raw = self.api.send_json_with(method, &format!("{SPCLIENT_BASE}/social-connect/{path}"), &headers, body.as_ref()).await?;
        if raw.iter().all(u8::is_ascii_whitespace) {
            return Ok(Value::Null);
        }
        Ok(serde_json::from_slice(&raw)?)
    }
    /// The Jam that the listener is in. It is only looked up, and none is made.
    pub async fn current(&self) -> Result<Option<Session>, SpotifyError> {
        match self.ask(Method::GET, "v2/sessions/current", None).await {
            Ok(v) => Ok(session(&v)),
            Err(SpotifyError::Status { status: 404 | 410, .. }) => Ok(None),
            Err(e) => Err(e),
        }
    }
    pub async fn start(&self) -> Result<Session, SpotifyError> {
        let body = json!({ "activate": true, "local_device_id": self.device });
        let v = match self.ask(Method::POST, "v3/sessions/new", Some(body)).await {
            // The way that older programs take.
            Err(SpotifyError::Status { status: 404 | 405, .. }) => {
                let device = crate::spclient::encode_segment(&self.device);
                self.ask(Method::GET, &format!("v2/sessions/current_or_new?activate=true&local_device_id={device}"), None).await?
            }
            other => other?,
        };
        read(&v, true).ok_or_else(unknown)
    }
    /// What an invitation leads to, before one takes it.
    pub async fn invitation(&self, token: &str) -> Result<Session, SpotifyError> {
        read(&self.ask(Method::GET, &format!("v2/sessions/info/{token}"), None).await?, false).ok_or_else(unknown)
    }
    /// Joins to add songs and to see the queue. The music stays on the device of the host. `attempt` is a number of its own.
    pub async fn join(&self, token: &str, attempt: &str) -> Result<Session, SpotifyError> {
        let body = json!({
            "join_token": token,
            "join_type": "deeplinking",
            "playback_control": "CONTROL",
            "local_device_id": self.device,
            "join_attempt_id": attempt,
            "permission_mode": "FULL",
        });
        read(&self.ask(Method::POST, "v3/sessions/join", Some(body)).await?, true).ok_or_else(unknown)
    }
    /// Leaves it, or ends it for everybody when it is the listener's own.
    pub async fn leave(&self, session: &str, mine: bool) -> Result<(), SpotifyError> {
        let out = if mine {
            self.ask(Method::DELETE, &format!("v3/sessions/{session}"), None).await
        } else {
            self.ask(Method::POST, &format!("v3/sessions/{session}/leave"), Some(json!({}))).await
        };
        match out {
            // It is over already, which is what was asked for. No answer in it can be read, and none is needed.
            Ok(_) | Err(SpotifyError::Json(_)) | Err(SpotifyError::Status { status: 404 | 410, .. }) => Ok(()),
            Err(e) => Err(e),
        }
    }
    pub async fn remove(&self, session: &str, member: &str) -> Result<(), SpotifyError> {
        let member = crate::spclient::encode_segment(member);
        done(self.ask(Method::POST, &format!("v3/sessions/{session}/member/{member}/kick"), Some(json!({}))).await)
    }
    /// Lets the guests only add songs, or change what plays too.
    pub async fn add_only(&self, on: bool) -> Result<(), SpotifyError> {
        let what = if on { "enabled" } else { "disabled" };
        done(self.ask(Method::PUT, &format!("v2/sessions/current/queue_only_mode/{what}"), Some(json!({}))).await)
    }
    /// Adds a song to the queue of a Jam of somebody else.
    pub async fn add(&self, session: &str, uri: &str) -> Result<(), SpotifyError> {
        let device = crate::spclient::encode_segment(&self.device);
        let body = json!({ "command": { "endpoint": "add_to_queue", "track": { "uri": uri } } });
        done(self.ask(Method::POST, &format!("v2/sessions/{session}/commands/from/{device}"), Some(body)).await)
    }
}
/// What was asked for is done, whatever the answer says about it.
fn done(out: Result<Value, SpotifyError>) -> Result<(), SpotifyError> {
    match out {
        Ok(_) | Err(SpotifyError::Json(_)) => Ok(()),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told() -> Value {
        json!({
            "timestamp": "1798000000500",
            "session_id": "s1",
            "join_session_token": "3vYQ7",
            "join_session_uri": "spotify:socialsession:3vYQ7",
            "session_owner_id": "m1",
            "session_members": [
                { "id": "m3", "username": "noor", "display_name": "Noor", "image_url": "http://i.scdn.co/image/n", "joined_timestamp": 30, "is_current_user": false },
                { "id": "m2", "username": "mira", "display_name": "Mira", "joined_timestamp": 20, "is_current_user": true },
                { "id": "m1", "username": "ida", "display_name": "Ida", "large_image_url": "https://i.scdn.co/image/i", "joined_timestamp": "10" },
                { "id": "m3", "username": "noor" },
                { "display_name": "nobody" },
            ],
            "is_session_owner": false,
            "active": true,
            "queue_only_mode": true,
            "maxMemberCount": 3,
            "host_device_info": { "device_name": "Kitchen", "device_type": "SPEAKER" },
            "user_capabilities": { "invite": true, "remove_participants": true },
        })
    }
    #[test]
    fn a_jam_is_read() {
        let s = session(&told()).unwrap();
        assert_eq!(s.people.iter().map(|p| (p.name.as_str(), p.host, p.me)).collect::<Vec<_>>(), [("Ida", true, false), ("Mira", false, true), ("Noor", false, false)]);
        assert_eq!((s.id.as_str(), s.device.as_str(), s.at, s.room), ("s1", "Kitchen", 1_798_000_000_500, 3));
        assert!(s.add_only && !s.mine && s.is_full() && !s.can_remove, "a guest removes nobody");
        assert_eq!(s.link().as_deref(), Some("https://open.spotify.com/socialsession/3vYQ7"));
        assert_eq!(crate::sharing::invitation(&s.link().unwrap()), Some(crate::sharing::Invitation::Jam("3vYQ7".into())));
        assert_eq!(s.people[2].picture.sources[0].url, "https://i.scdn.co/image/n");
        // The same in the other way to write names, in an envelope, and with hardly anything in it.
        let s = session(&json!({ "session": { "sessionId": "s2", "sessionOwnerId": "ida", "joinSessionUri": "spotify:socialsession:abcd", "sessionMembers": [{ "username": "ida", "displayName": "Ida", "isCurrentUser": true }] } })).unwrap();
        assert!(s.mine && s.can_remove && s.people[0].host && !s.is_full());
        assert_eq!((s.token.as_str(), s.room), ("abcd", ROOM));
        assert_eq!(session(&json!({ "session_id": "s3" })).unwrap().link(), None);
        // One that waits to be begun, and what is no Jam at all.
        let mut waits = told();
        waits["active"] = json!(false);
        for other in [waits, json!({}), json!([]), Value::Null, json!({ "session_members": 3 })] {
            assert_eq!(session(&other), None, "{other}");
        }
    }
    #[test]
    fn an_invitation_needs_no_id() {
        let mut v = told();
        v.as_object_mut().unwrap().remove("session_id");
        assert!(read(&v, true).is_none());
        assert_eq!(read(&v, false).unwrap().host().unwrap().name, "Ida");
        assert!(read(&json!({ "error_type": "NOT_FOUND" }), false).is_none());
    }
    #[test]
    fn news_about_a_jam_are_told_apart() {
        let of = |reason: &str| push(&json!({ "reason": reason, "session": told() }));
        assert!(matches!(of("USER_JOINED"), Some(Push::Now(s)) if s.id == "s1"));
        assert!(matches!(of("something new"), Some(Push::Now(_))));
        assert_eq!([of("SESSION_DELETED"), of("YOU_LEFT"), of("you_were_kicked")], [Some(Push::Over), Some(Push::Left), Some(Push::Removed)]);
        assert_eq!(push(&json!({ "reason": "USER_LEFT" })), Some(Push::Ask));
        assert_eq!((push(&json!({})), push(&json!("x"))), (None, None));
    }
    #[test]
    fn those_who_come_and_go_are_found() {
        let now = session(&told()).unwrap();
        let mut before = now.clone();
        before.people.retain(|p| p.host);
        assert_eq!(now.more_than(&before).iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Noor"], "the listener knows about themselves");
        assert!(before.more_than(&now).is_empty());
    }
    #[test]
    fn a_no_says_why() {
        let of = |status, body: &str| Trouble::of(&SpotifyError::Status { status, body: body.into() });
        assert_eq!(of(403, r#"{"message":"FREE_USER_NOT_ALLOWED"}"#), Trouble::Premium);
        assert_eq!(of(409, r#"{"error_type":"TOO_MANY_PARTICIPANTS"}"#), Trouble::Full);
        assert_eq!([of(404, ""), of(403, ""), of(503, ""), of(200, "")], [Trouble::Over, Trouble::Refused, Trouble::Away, Trouble::Refused]);
    }
}
