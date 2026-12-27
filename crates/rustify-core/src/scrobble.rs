//! Tells ListenBrainz and Last.fm which songs were heard. Both have a public interface with a page on it:
//! <https://listenbrainz.readthedocs.io/en/latest/users/api/core.html> and <https://www.last.fm/api/scrobbling>.
//!
//! Nothing here is asked for on its own: whoever calls it knows that the listener has turned the service on. Last.fm
//! wants a key and a secret for each program. A secret in open source is none, so the listener brings their own.
use crate::login::{read_private, write_private};
use crate::SpotifyError;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

pub const LISTENBRAINZ: &str = "https://api.listenbrainz.org";
pub const LASTFM: &str = "https://ws.audioscrobbler.com/2.0/";
/// Where the listener lets a program in.
const LASTFM_DOOR: &str = "https://www.last.fm/api/auth/";
/// How many plays go in one request.
pub const LISTENBRAINZ_MOST: usize = 100;
pub const LASTFM_MOST: usize = 50;
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// A song that was heard, as far as the services want to know about it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Listen {
    /// When it began, in seconds since 1970.
    pub at: u64,
    pub title: String,
    pub artists: Vec<String>,
    pub album: String,
    /// Its length in milliseconds, or 0.
    pub ms: u64,
    /// Its page on the web. A file of this computer has none.
    pub link: String,
}

/// The keys of the listener. They are never shown again, which is why this has no `Debug`.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Accounts {
    pub listenbrainz: Option<Token>,
    pub lastfm: Option<Session>,
}
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Token {
    pub name: String,
    pub token: String,
}
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub name: String,
    pub key: String,
    pub secret: String,
    pub session: String,
}
impl Accounts {
    /// The ones from the last time. Without a file, or with one of another user, there are none.
    pub fn load(file: &Path) -> Self {
        read_private(file).map(|r| r.0).unwrap_or_default()
    }
    /// Only this user can read the file, and it is encrypted where the system keeps a key for that.
    pub fn save(&self, file: &Path) -> Result<(), SpotifyError> {
        if self == &Self::default() {
            return match std::fs::remove_file(file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
                _ => Ok(()),
            };
        }
        write_private(file, self)
    }
}

/// What a service says to plays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Answer {
    Taken,
    /// It cannot be reached or has too much to do. It may say for how long.
    Later(Option<Duration>),
    /// The login is no longer good.
    SignIn,
    /// It does not want these plays, and never will.
    Never,
}
/// Why a login did not work.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stop {
    /// The key is not one.
    Refused,
    /// The listener took too long in the browser, or said no.
    Over,
    Later,
}

/// A client for a few requests. It is made anew each time, because the proxy may be another one by then.
pub fn client() -> Client {
    let agent = format!("Rustify/{VERSION}");
    crate::proxy::client_builder().user_agent(agent).timeout(Duration::from_secs(20)).build().unwrap_or_default()
}
/// Keys are typed or pasted, so they may be anything.
fn is_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= 200 && key.bytes().all(|b| b.is_ascii_graphic())
}

/// Whose token it is.
pub async fn listenbrainz_name(client: &Client, root: &str, token: &str) -> Result<String, Stop> {
    if !is_key(token) {
        return Err(Stop::Refused);
    }
    let answer = client.get(format!("{root}/1/validate-token")).header("Authorization", format!("Token {token}")).send().await;
    let answer = answer.map_err(|_| Stop::Later)?;
    match answer.status().as_u16() {
        200 => (),
        400 | 401 | 403 => return Err(Stop::Refused),
        _ => return Err(Stop::Later),
    }
    let said: Value = answer.json().await.map_err(|_| Stop::Later)?;
    match (said["valid"].as_bool(), said["user_name"].as_str()) {
        (Some(true), Some(name)) => Ok(name.into()),
        (Some(false), _) => Err(Stop::Refused),
        _ => Err(Stop::Later),
    }
}
/// The body for these plays, or for the song that plays now.
fn listenbrainz_body(listens: &[Listen], now: bool) -> Value {
    let one = |l: &Listen| {
        let mut more = json!({
            "media_player": "Rustify",
            "submission_client": "Rustify",
            "submission_client_version": VERSION,
            "artist_names": l.artists,
        });
        if l.ms > 0 {
            more["duration_ms"] = l.ms.into()
        }
        if !l.link.is_empty() {
            more["music_service"] = "spotify.com".into();
            more["origin_url"] = l.link.as_str().into()
        }
        let mut song = json!({ "artist_name": l.artists.join(", "), "track_name": l.title, "additional_info": more });
        if !l.album.is_empty() {
            song["release_name"] = l.album.as_str().into()
        }
        let mut one = json!({ "track_metadata": song });
        if !now {
            one["listened_at"] = l.at.into()
        }
        one
    };
    let kind = match listens.len() {
        _ if now => "playing_now",
        1 => "single",
        _ => "import",
    };
    json!({ "listen_type": kind, "payload": listens.iter().map(one).collect::<Vec<_>>() })
}
/// Sends plays, or with `now` the one song that plays.
pub async fn listenbrainz(client: &Client, root: &str, token: &str, listens: &[Listen], now: bool) -> Answer {
    let ask = client.post(format!("{root}/1/submit-listens")).header("Authorization", format!("Token {token}"));
    let Ok(answer) = ask.json(&listenbrainz_body(listens, now)).send().await else { return Answer::Later(None) };
    let wait = answer.headers().get("X-RateLimit-Reset-In").and_then(|v| v.to_str().ok()?.trim().parse().ok());
    match answer.status().as_u16() {
        200..=299 => Answer::Taken,
        401 | 403 => Answer::SignIn,
        400 | 413 => Answer::Never,
        429 => Answer::Later(wait.map(|s: u64| Duration::from_secs(s.max(1)))),
        // The header is there with every answer, and says nothing about when an error is over.
        _ => Answer::Later(None),
    }
}

type Fields = Vec<(String, String)>;
fn fields(all: &[(&str, &str)]) -> Fields {
    all.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}
/// Proves that a request comes from somebody who knows the secret, without saying it.
fn signed(mut all: Fields, secret: &str) -> Fields {
    all.sort();
    let text: String = all.iter().flat_map(|(k, v)| [k.as_str(), v.as_str()]).chain([secret]).collect();
    all.push(("api_sig".into(), md5(text.as_bytes())));
    // This one is not part of the signature.
    all.push(("format".into(), "json".into()));
    all
}
/// The answer, or the number of the error, or nothing that makes sense.
async fn lastfm_call(client: &Client, root: &str, all: Fields, secret: &str) -> Result<Value, Option<i64>> {
    let answer = client.post(root).form(&signed(all, secret)).send().await.map_err(|_| None)?;
    // Errors have a number in their text. The status is 200 for some of them.
    let fine = answer.status().is_success();
    let said: Value = answer.json().await.map_err(|_| None)?;
    match said["error"].as_i64() {
        Some(code) => Err(Some(code)),
        None if fine => Ok(said),
        None => Err(None),
    }
}
/// The first step of a login: something that the listener says yes to in the browser, at the second address.
pub async fn lastfm_token(client: &Client, root: &str, key: &str, secret: &str) -> Result<(String, String), Stop> {
    if !is_key(key) || !is_key(secret) {
        return Err(Stop::Refused);
    }
    let said = lastfm_call(client, root, fields(&[("method", "auth.getToken"), ("api_key", key)]), secret).await.map_err(|code| match code {
        Some(4 | 6 | 10 | 13 | 26) => Stop::Refused,
        _ => Stop::Later,
    })?;
    let token = said["token"].as_str().filter(|t| is_key(t)).ok_or(Stop::Later)?;
    let door = reqwest::Url::parse_with_params(LASTFM_DOOR, [("api_key", key), ("token", token)]).map_err(|_| Stop::Refused)?;
    Ok((token.into(), door.into()))
}
/// The second step, `None` as long as the listener has not said yes.
pub async fn lastfm_session(client: &Client, root: &str, key: &str, secret: &str, token: &str) -> Result<Option<Session>, Stop> {
    let all = fields(&[("method", "auth.getSession"), ("api_key", key), ("token", token)]);
    match lastfm_call(client, root, all, secret).await {
        Ok(said) => {
            let of = |name: &str| said["session"][name].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
            let (name, session) = of("name").zip(of("key")).ok_or(Stop::Later)?;
            Ok(Some(Session { name, key: key.into(), secret: secret.into(), session }))
        }
        Err(Some(14)) => Ok(None),
        Err(Some(4 | 15)) => Err(Stop::Over),
        Err(Some(10 | 13 | 26)) => Err(Stop::Refused),
        Err(_) => Err(Stop::Later),
    }
}
/// The fields for these plays, or for the song that plays now.
fn lastfm_fields(account: &Session, listens: &[Listen], now: bool) -> Fields {
    let method = if now { "track.updateNowPlaying" } else { "track.scrobble" };
    let mut all = fields(&[("method", method), ("api_key", &account.key), ("sk", &account.session)]);
    for (n, l) in listens.iter().enumerate() {
        let mut add = |name: &str, value: String| {
            if !value.is_empty() {
                all.push((if now { name.into() } else { format!("{name}[{n}]") }, value))
            }
        };
        // Their pages belong to one artist each. All names at once would make a new one.
        add("artist", l.artists.first().cloned().unwrap_or_default());
        add("track", l.title.clone());
        add("album", l.album.clone());
        add("duration", if l.ms > 0 { (l.ms / 1000).to_string() } else { String::new() });
        if !now {
            add("timestamp", l.at.to_string())
        }
    }
    all
}
/// Sends plays, or with `now` the one song that plays.
pub async fn lastfm(client: &Client, root: &str, account: &Session, listens: &[Listen], now: bool) -> Answer {
    match lastfm_call(client, root, lastfm_fields(account, listens, now), &account.secret).await {
        Ok(_) => Answer::Taken,
        Err(None | Some(11 | 16 | 29)) => Answer::Later(None),
        Err(Some(4 | 9 | 10 | 13 | 26)) => Answer::SignIn,
        Err(_) => Answer::Never,
    }
}

/// Last.fm signs with this, where nothing stronger will do. It keeps no secret of ours.
fn md5(data: &[u8]) -> String {
    const TURNS: [[u32; 4]; 4] = [[7, 12, 17, 22], [5, 9, 14, 20], [4, 11, 16, 23], [6, 10, 15, 21]];
    let mut all = data.to_vec();
    all.push(0x80);
    while all.len() % 64 != 56 {
        all.push(0)
    }
    all.extend((data.len() as u64 * 8).to_le_bytes());
    let mut sum: [u32; 4] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
    for block in all.chunks_exact(64) {
        let word = |n: usize| u32::from_le_bytes([block[n * 4], block[n * 4 + 1], block[n * 4 + 2], block[n * 4 + 3]]);
        let [mut a, mut b, mut c, mut d] = sum;
        for i in 0..64 {
            let (mixed, n) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let sine = (((i + 1) as f64).sin().abs() * 4_294_967_296.) as u32;
            let turned = a.wrapping_add(mixed).wrapping_add(sine).wrapping_add(word(n)).rotate_left(TURNS[i / 16][i % 4]);
            (a, d, c, b) = (d, c, b, b.wrapping_add(turned))
        }
        for (s, v) in sum.iter_mut().zip([a, b, c, d]) {
            *s = s.wrapping_add(v)
        }
    }
    sum.iter().flat_map(|v| v.to_le_bytes()).map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::sync::mpsc::{channel, Receiver};

    /// Answers one request after the other with these, and tells what they were.
    fn server(answers: Vec<(&'static str, &'static str)>) -> (String, Receiver<String>) {
        let door = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let root = format!("http://{}", door.local_addr().unwrap());
        let (tell, heard) = channel();
        std::thread::spawn(move || {
            for (head, body) in answers {
                let (mut guest, _) = door.accept().unwrap();
                let (mut all, mut part) = (Vec::new(), [0; 4096]);
                loop {
                    let n = guest.read(&mut part).unwrap();
                    all.extend_from_slice(&part[..n]);
                    let text = String::from_utf8_lossy(&all).into_owned();
                    let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
                    let long = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length: ")?.parse().ok()).unwrap_or(0);
                    if body.len() >= long {
                        break;
                    }
                }
                tell.send(String::from_utf8(all).unwrap()).unwrap();
                let _ = write!(guest, "HTTP/1.1 {head}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
            }
        });
        (root, heard)
    }
    fn direct() -> Client {
        Client::builder().no_proxy().timeout(Duration::from_secs(10)).build().unwrap()
    }
    fn song(n: u64) -> Listen {
        Listen {
            at: 1_700_000_000 + n,
            title: format!("Song & {n}"),
            artists: vec!["Ada Bell".into(), "Björk".into()],
            album: "Tides".into(),
            ms: 201_500,
            link: "https://open.spotify.com/track/abc".into(),
        }
    }
    fn account() -> Session {
        Session { name: "listener".into(), key: "made-up-key".into(), secret: "made-up-secret".into(), session: "made-up-session".into() }
    }

    #[test]
    fn sums_are_those_of_the_standard() {
        for (text, sum) in [
            ("", "d41d8cd98f00b204e9800998ecf8427e"),
            ("a", "0cc175b9c0f1b6a831c399e269772661"),
            ("abc", "900150983cd24fb0d6963f7d28e17f72"),
            ("message digest", "f96b697d7cb7938d525a2f31aaf161d0"),
            ("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789", "d174ab98d277d9f5a5611c2c9f419d9f"),
            (&"1234567890".repeat(8), "57edf4a22be3c955ac49da2e2107b67a"),
        ] {
            assert_eq!(md5(text.as_bytes()), sum, "{text}");
        }
    }
    #[test]
    fn a_signature_covers_everything_in_the_order_of_the_names() {
        let plays: Vec<_> = (0..11).map(song).collect();
        let all = signed(lastfm_fields(&account(), &plays, false), "made-up-secret");
        let at = |name: &str| all.iter().position(|f| f.0 == name).unwrap();
        assert!(at("artist[10]") < at("artist[1]"), "by their letters, not by their numbers");
        assert_eq!(all.last().unwrap(), &("format".to_owned(), "json".to_owned()));
        let text: String = all[..all.len() - 2].iter().map(|(k, v)| format!("{k}{v}")).collect();
        assert_eq!(all[all.len() - 2], ("api_sig".to_owned(), md5(format!("{text}made-up-secret").as_bytes())));
        assert!(all.contains(&("artist[3]".into(), "Ada Bell".into())), "one artist");
        assert!(all.contains(&("duration[3]".into(), "201".into())) && all.contains(&("timestamp[3]".into(), "1700000003".into())));
        let now = lastfm_fields(&account(), &plays[..1], true);
        assert!(now.contains(&("track".into(), "Song & 0".into())) && now.iter().all(|f| !f.0.starts_with("timestamp")));
    }
    #[test]
    fn plays_for_listenbrainz_say_when_and_from_where() {
        let one = listenbrainz_body(&[song(5)], false);
        assert_eq!((one["listen_type"].as_str(), one["payload"][0]["listened_at"].as_u64()), (Some("single"), Some(1_700_000_005)));
        let song_ = &one["payload"][0]["track_metadata"];
        assert_eq!((song_["artist_name"].as_str(), song_["release_name"].as_str()), (Some("Ada Bell, Björk"), Some("Tides")));
        assert_eq!(song_["additional_info"]["music_service"], "spotify.com");
        assert_eq!(listenbrainz_body(&[song(1), song(2)], false)["listen_type"], "import");
        let file = Listen { album: String::new(), link: String::new(), ms: 0, ..song(1) };
        let now = listenbrainz_body(&[file], true);
        assert_eq!(now["listen_type"], "playing_now");
        assert!(now["payload"][0].get("listened_at").is_none(), "they refuse it with a time");
        let more = &now["payload"][0]["track_metadata"];
        assert!(more.get("release_name").is_none() && more["additional_info"].get("origin_url").is_none() && more["additional_info"].get("duration_ms").is_none());
    }
    #[tokio::test]
    async fn listenbrainz_checks_a_token_and_takes_plays() {
        let (root, heard) = server(vec![
            ("200 OK", r#"{"code":200,"message":"Token valid.","valid":true,"user_name":"listener"}"#),
            ("200 OK", r#"{"code":200,"message":"Token invalid.","valid":false}"#),
            ("200 OK", r#"{"status":"ok"}"#),
            ("429 Too Many Requests\r\nX-RateLimit-Reset-In: 7", "{}"),
            ("401 Unauthorized", "{}"),
            ("400 Bad Request", "{}"),
            ("502 Bad Gateway", "<html>"),
            ("503 Service Unavailable\r\nX-RateLimit-Reset-In: 0", "{}"),
            ("429 Too Many Requests\r\nX-RateLimit-Reset-In: 0", "{}"),
        ]);
        let c = direct();
        assert_eq!(listenbrainz_name(&c, &root, "made-up").await, Ok("listener".into()));
        assert!(heard.recv().unwrap().to_lowercase().contains("authorization: token made-up\r\n"));
        assert_eq!(listenbrainz_name(&c, &root, "wrong").await, Err(Stop::Refused));
        assert_eq!(listenbrainz_name(&c, &root, "two\nlines").await, Err(Stop::Refused), "without asking");
        let mut answers = Vec::new();
        for _ in 0..7 {
            answers.push(listenbrainz(&c, &root, "made-up", &[song(1)], false).await)
        }
        assert_eq!(answers, [Answer::Taken, Answer::Later(Some(Duration::from_secs(7))), Answer::SignIn, Answer::Never, Answer::Later(None), Answer::Later(None), Answer::Later(Some(Duration::from_secs(1)))]);
        assert!(heard.iter().nth(1).unwrap().starts_with("POST /1/submit-listens "));
        assert_eq!(listenbrainz(&c, "http://127.0.0.1:1", "made-up", &[song(1)], false).await, Answer::Later(None), "nobody there");
    }
    #[tokio::test]
    async fn last_fm_lets_the_listener_in_and_takes_plays() {
        let (root, heard) = server(vec![
            ("200 OK", r#"{"token":"made-up-token"}"#),
            ("403 Forbidden", r#"{"error":14,"message":"This token has not been authorized"}"#),
            ("200 OK", r#"{"session":{"subscriber":0,"name":"listener","key":"made-up-session"}}"#),
            ("200 OK", r#"{"scrobbles":{"@attr":{"accepted":1,"ignored":0}}}"#),
            // Some errors come with a status that looks fine.
            ("200 OK", r#"{"error":9,"message":"Invalid session key"}"#),
            ("400 Bad Request", r#"{"error":6,"message":"Invalid parameters"}"#),
            ("503 Service Unavailable", r#"{"error":11,"message":"Service Offline"}"#),
            ("403 Forbidden", r#"{"error":10,"message":"Invalid API key"}"#),
            ("403 Forbidden", r#"{"error":15,"message":"This token has expired"}"#),
        ]);
        let (c, a) = (direct(), account());
        let (token, door) = lastfm_token(&c, &root, &a.key, &a.secret).await.unwrap();
        assert_eq!(door, "https://www.last.fm/api/auth/?api_key=made-up-key&token=made-up-token");
        let asked = heard.recv().unwrap();
        assert!(asked.contains(&format!("api_sig={}", md5(b"api_keymade-up-keymethodauth.getTokenmade-up-secret"))));
        assert!(!asked.contains("made-up-secret"), "the secret stays here");
        assert!(lastfm_session(&c, &root, &a.key, &a.secret, &token).await == Ok(None));
        assert!(lastfm_session(&c, &root, &a.key, &a.secret, &token).await == Ok(Some(account())));
        let mut answers = Vec::new();
        for _ in 0..4 {
            answers.push(lastfm(&c, &root, &a, &[song(1)], false).await)
        }
        assert_eq!(answers, [Answer::Taken, Answer::SignIn, Answer::Never, Answer::Later(None)]);
        assert_eq!(lastfm_token(&c, &root, &a.key, &a.secret).await, Err(Stop::Refused));
        assert!(lastfm_session(&c, &root, &a.key, &a.secret, &token).await == Err(Stop::Over));
    }
    #[test]
    fn keys_are_kept_and_go_with_the_last_account() {
        let file = std::env::temp_dir().join(format!("rustify-scrobble-{}", std::process::id())).join("scrobble.json");
        let all = Accounts { listenbrainz: Some(Token { name: "listener".into(), token: "made-up-token".into() }), lastfm: Some(account()) };
        // Not where a test may not ask the system for its key.
        #[cfg(not(target_os = "macos"))]
        {
            all.save(&file).unwrap();
            assert!(Accounts::load(&file) == all);
            #[cfg(windows)]
            assert!(!std::fs::read_to_string(&file).unwrap().contains("made-up"), "nobody else can read them");
        }
        let _ = all;
        Accounts::default().save(&file).unwrap();
        assert!(!file.exists() && Accounts::load(&file) == Accounts::default());
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }
}
