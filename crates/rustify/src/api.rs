//! A small web server for programs on this computer that want to know what plays and to control it: keys of a
//! Stream Deck, a page in OBS, scripts, and assistants that speak the Model Context Protocol.
//!
//! It is off until the listener turns it on, listens on 127.0.0.1 alone, and answers nobody without the key.
//! A web page in the browser of the listener can reach 127.0.0.1 too, so the `Host` and `Origin` that a
//! request names are looked at before anything else.
use super::*;
use crate::orders::{Answer, Kind, Line, Order, ORDERS};
use serde_json::{json, Value};
use crate::library::{setting_row, settings_hit_any, settings_mark, toggle_in};
use std::{net::Ipv4Addr, path::Path, sync::Mutex};
use tokio::{
    io::{AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

/// Below the ones that systems hand out on their own.
const PORT: u16 = 28471;
/// How long the start of a request and its body may be, in bytes.
const HEAD: usize = 16 * 1024;
const BODY: usize = 64 * 1024;
/// How many talk to it at once.
const GUESTS: usize = 32;
/// Letters of the key: 32 bytes.
const KEY: usize = 43;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Status {
    #[default]
    Off,
    Starting,
    Ready,
    /// Something else has the port.
    Taken,
}
#[derive(Default)]
struct Shared {
    status: Status,
    key: String,
}
struct Running {
    port: u16,
    shared: Arc<Mutex<Shared>>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Running {
    fn drop(&mut self) {
        // Everybody who is connected goes with it.
        self.task.abort()
    }
}
/// The server, as the window sees it.
#[derive(Default)]
pub struct Api {
    running: Option<Running>,
    /// The next start throws the key away and makes another one.
    renew: bool,
}

fn key_file() -> PathBuf {
    // Tests have no business in the folder of the listener.
    let dir = if cfg!(test) { std::env::temp_dir().join(format!("rustify-test-{}", std::process::id())) } else { user_data::data_dir() };
    dir.join("control.key")
}
fn random() -> String {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    use ring::rand::{SecureRandom, SystemRandom};
    let mut bytes = [0u8; 32];
    // Without a random number there is no key, and nobody gets in.
    match SystemRandom::new().fill(&mut bytes) {
        Ok(()) => URL_SAFE_NO_PAD.encode(bytes),
        Err(_) => String::new(),
    }
}
fn is_key(key: &str) -> bool {
    key.len() == KEY && key.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}
/// The key from the last time, or a new one.
fn load_key(at: &Path, renew: bool) -> String {
    let old = std::fs::read_to_string(at).map(|k| k.trim().to_owned()).ok();
    if let Some(key) = old.filter(|k| !renew && is_key(k)) {
        return key;
    }
    let key = random();
    let mut how = std::fs::File::options();
    how.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut how, 0o600);
    if let Some(dir) = at.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut file) = how.open(at) {
        let _ = std::io::Write::write_all(&mut file, key.as_bytes());
    }
    key
}

impl Api {
    /// Starts and stops the server as the settings say.
    pub fn follow(&mut self, on: bool, port: u16, line: &Line) {
        let port = if port == 0 { PORT } else { port };
        if !on {
            self.running = None;
        } else if self.running.as_ref().is_none_or(|r| r.port != port) {
            let shared = Arc::new(Mutex::new(Shared { status: Status::Starting, key: String::new() }));
            let task = tokio::spawn(serve(shared.clone(), port, std::mem::take(&mut self.renew), line.clone()));
            self.running = Some(Running { port, shared, task });
        }
    }
    pub fn status(&self) -> Status {
        self.running.as_ref().map_or(Status::Off, |r| r.shared.lock().unwrap_or_else(|e| e.into_inner()).status)
    }
    /// Where it listens and its key, while it does.
    pub fn door(&self) -> Option<(u16, String)> {
        let r = self.running.as_ref()?;
        let shared = r.shared.lock().unwrap_or_else(|e| e.into_inner());
        (shared.status == Status::Ready).then(|| (r.port, shared.key.clone()))
    }
    fn renew(&mut self) {
        self.renew = true;
        self.running = None;
    }
}

async fn serve(shared: Arc<Mutex<Shared>>, port: u16, renew: bool, line: Line) {
    let set = |status| {
        let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
        if s.status != status {
            s.status = status;
            drop(s);
            tray::wake()
        }
    };
    let key = tokio::task::spawn_blocking(move || load_key(&key_file(), renew)).await.unwrap_or_default();
    if !is_key(&key) {
        return set(Status::Off);
    }
    shared.lock().unwrap_or_else(|e| e.into_inner()).key = key.clone();
    let mut tries = 0;
    let door = loop {
        match TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await {
            Ok(door) => break door,
            // The server before this one may take a moment to go.
            Err(_) if tries < 8 => tries += 1,
            Err(_) => {
                set(Status::Taken);
                tokio::time::sleep(Duration::from_secs(3)).await
            }
        }
        tokio::time::sleep(Duration::from_millis(60)).await
    };
    set(Status::Ready);
    let house = Arc::new(House { port, key, line });
    let mut guests = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            guest = door.accept(), if guests.len() < GUESTS => match guest {
                Ok((guest, _)) => {
                    let house = house.clone();
                    guests.spawn(async move { _ = house.welcome(guest).await });
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
            },
            Some(_) = guests.join_next() => (),
        }
    }
}

/// A request as it came in.
#[derive(Debug, Default, PartialEq)]
struct Request {
    method: String,
    path: String,
    query: Vec<(String, String)>,
    /// With names in small letters.
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}
/// `None` for a request that is not one.
fn read_head(head: &str) -> Option<Request> {
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, target, version) = (first.next()?, first.next()?, first.next()?);
    if first.next().is_some() || !version.starts_with("HTTP/1.") || !target.starts_with('/') {
        return None;
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut headers = Vec::new();
    for line in lines.filter(|l| !l.is_empty()) {
        let (name, value) = line.split_once(':')?;
        if name.is_empty() || name.contains(|c: char| c.is_whitespace() || c.is_control()) {
            return None;
        }
        headers.push((name.to_ascii_lowercase(), value.trim().to_owned()))
    }
    Some(Request {
        method: method.into(),
        path: path.into(),
        query: query.split('&').filter(|p| !p.is_empty()).map(|p| p.split_once('=').unwrap_or((p, ""))).map(|(k, v)| (unescape(k), unescape(v))).collect(),
        headers,
        body: Vec::new(),
    })
}
/// Reads the letters behind `%20` and the like.
fn unescape(text: &str) -> String {
    let (mut out, mut bytes) = (Vec::with_capacity(text.len()), text.bytes().enumerate());
    while let Some((n, b)) = bytes.next() {
        let hex = || text.get(n + 1..n + 3).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (b, (b == b'%').then(hex).flatten()) {
            (_, Some(byte)) => {
                bytes.nth(1);
                out.push(byte)
            }
            // `value=+5` is written by hand, and a plus further on stands for a space.
            (b'+', _) if n > 0 => out.push(b' '),
            _ => out.push(b),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
impl Request {
    async fn read(guest: &mut TcpStream) -> Result<Self, Reply> {
        let (mut all, mut part) = (Vec::new(), [0u8; 4096]);
        let bad = |status, text: &str| Err(Reply::error(status, text));
        let head = loop {
            if let Some(n) = all.windows(4).position(|w| w == b"\r\n\r\n") {
                break n;
            }
            if all.len() > HEAD {
                return bad(431, "The request is too long");
            }
            match guest.read(&mut part).await {
                Ok(n) if n > 0 => all.extend_from_slice(&part[..n]),
                _ => return bad(400, "The request ended too soon"),
            }
        };
        let Some(mut request) = std::str::from_utf8(&all[..head]).ok().and_then(read_head) else {
            return bad(400, "This is no request");
        };
        if request.header("transfer-encoding").is_some() {
            return bad(411, "Send a Content-Length");
        }
        let long = match request.header("content-length").map(str::parse::<usize>) {
            None => 0,
            Some(Ok(n)) if n <= BODY => n,
            Some(Ok(_)) => return bad(413, "The request is too long"),
            Some(Err(_)) => return bad(400, "This is no request"),
        };
        request.body = all.split_off(head + 4);
        while request.body.len() < long {
            match guest.read(&mut part).await {
                Ok(n) if n > 0 => request.body.extend_from_slice(&part[..n]),
                _ => return bad(400, "The request ended too soon"),
            }
        }
        request.body.truncate(long);
        Ok(request)
    }
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|h| h.0 == name).map(|h| h.1.as_str())
    }
    fn asked(&self, name: &str) -> Option<&str> {
        self.query.iter().find(|q| q.0 == name).map(|q| q.1.as_str())
    }
    /// The key that came with it.
    fn key(&self) -> Option<&str> {
        let bearer = |v: &'_ str| v.get(..7).is_some_and(|b| b.eq_ignore_ascii_case("bearer "));
        self.header("authorization").filter(|v| bearer(v)).map(|v| v[7..].trim()).or_else(|| self.asked("key"))
    }
}

struct Reply {
    status: u16,
    kind: &'static str,
    more: String,
    body: String,
}
impl Reply {
    fn json(status: u16, body: &impl serde::Serialize) -> Self {
        Self { status, kind: "application/json", more: String::new(), body: serde_json::to_string(body).unwrap_or_default() }
    }
    fn error(status: u16, text: &str) -> Self {
        Self::json(status, &Answer::no(text))
    }
    async fn send(self, to: &mut (impl AsyncWrite + Unpin)) -> std::io::Result<()> {
        let head = head(self.status, self.kind, &format!("Content-Length: {}\r\n{}", self.body.len(), self.more));
        to.write_all((head + &self.body).as_bytes()).await?;
        to.shutdown().await
    }
}
fn head(status: u16, kind: &str, more: &str) -> String {
    let word = match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        _ => "Error",
    };
    // An address may hold the key, so nothing else is to learn or keep it.
    format!(
        "HTTP/1.1 {status} {word}\r\nContent-Type: {kind}; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\
         X-Content-Type-Options: nosniff\r\nConnection: close\r\n{more}\r\n"
    )
}
/// Compares all of it, so that the time tells nothing about how much was right.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |all, (a, b)| all | (a ^ b)) == 0
}

struct House {
    port: u16,
    key: String,
    line: Line,
}
impl House {
    async fn welcome(&self, mut guest: TcpStream) -> std::io::Result<()> {
        let request = tokio::time::timeout(Duration::from_secs(10), Request::read(&mut guest)).await?;
        let reply = match request {
            Err(reply) => reply,
            Ok(r) => match self.refuse(&r) {
                Some(reply) => reply,
                None if (r.method.as_str(), r.path.as_str()) == ("GET", "/v1/events") => return self.events(guest).await,
                None => self.answer(&r).await,
            },
        };
        reply.send(&mut guest).await
    }
    /// Why this request is not listened to.
    fn refuse(&self, r: &Request) -> Option<Reply> {
        // A page on the web can give its own name the address 127.0.0.1. Then this is not the name here.
        let own = |host: &str| host.rsplit_once(':').is_some_and(|(name, port)| ["127.0.0.1", "localhost"].contains(&name) && port == self.port.to_string());
        let hosts: Vec<_> = r.headers.iter().filter(|h| h.0 == "host").collect();
        if hosts.len() != 1 || !own(&hosts[0].1) {
            return Some(Reply::error(403, "Use the address 127.0.0.1"));
        }
        if r.headers.iter().any(|h| h.0 == "origin" && !h.1.strip_prefix("http://").is_some_and(own)) {
            return Some(Reply::error(403, "Web pages have no access"));
        }
        if !r.key().is_some_and(|k| same(k, &self.key)) {
            return Some(Reply { more: "WWW-Authenticate: Bearer\r\n".into(), ..Reply::error(401, "The key is missing or wrong. It is in the settings of Rustify") });
        }
        None
    }
    async fn events(&self, guest: TcpStream) -> std::io::Result<()> {
        let (mut read, mut write) = guest.into_split();
        write.write_all((head(200, "text/event-stream", "") + "retry: 2000\n\n").as_bytes()).await?;
        let mut state = self.line.follow();
        state.mark_changed();
        let mut rest = [0u8; 64];
        loop {
            let news = tokio::select! {
                change = state.changed() => match change {
                    Ok(()) => Some(state.borrow_and_update().clone()),
                    Err(_) => return Ok(()),
                },
                // Only this shows that somebody left without a word.
                _ = tokio::time::sleep(Duration::from_secs(20)) => None,
                n = read.read(&mut rest) => match n {
                    Ok(n) if n > 0 => continue,
                    _ => return Ok(()),
                },
            };
            let text = match news {
                // Nothing is known yet right after the first one asked.
                Some(now) if now.status.is_empty() => continue,
                Some(now) => format!("event: state\ndata: {}\n\n", serde_json::to_string(&*now)?),
                None => ":\n\n".into(),
            };
            tokio::time::timeout(Duration::from_secs(10), write.write_all(text.as_bytes())).await??
        }
    }
    async fn answer(&self, r: &Request) -> Reply {
        let (get, post) = (r.method == "GET", r.method == "POST");
        let name = r.path.strip_prefix("/v1/");
        match (r.path.as_str(), name) {
            ("/mcp", _) if post => return self.assistant(r).await,
            ("/" | "/v1", _) if get => {
                let all: Vec<_> = commands().map(|(name, value, what)| json!({ "path": format!("/v1/{name}"), "value": value, "does": what })).collect();
                return Reply::json(200, &json!({ "name": "Rustify", "version": updater::CURRENT_VERSION, "get": ["/v1/state", "/v1/events", "/v1/devices", "/overlay"], "post": all }));
            }
            ("/overlay", _) if get => return overlay(),
            (_, Some("state")) if get => return self.told(Order::Now).await,
            (_, Some("devices")) if get => return self.told(Order::Devices).await,
            (_, Some(name)) if post => {
                let Some(_) = commands().find(|c| c.0 == name) else { return Reply::error(404, "There is no such command") };
                let body: Value = serde_json::from_slice(&r.body).unwrap_or_default();
                let word = |key: &str| r.asked(key).map(str::to_owned).or_else(|| said(&body[key]));
                // Words alone will do.
                let bare = || Some(std::str::from_utf8(&r.body).ok()?.trim().to_owned()).filter(|_| !body.is_object());
                let value = word("value").or_else(bare).unwrap_or_default();
                return match Order::parse(name, &value, word("kind").as_deref().and_then(Kind::parse)) {
                    Err(e) => Reply::error(400, &e),
                    Ok(order) => {
                        let answer = self.line.ask(order).await;
                        Reply::json(if answer.ok { 200 } else { 409 }, &answer)
                    }
                };
            }
            ("/" | "/v1" | "/mcp" | "/overlay", _) | (_, Some("state" | "devices" | "events")) => (),
            (_, Some(name)) if commands().any(|c| c.0 == name) => (),
            _ => return Reply::error(404, "There is nothing here"),
        }
        Reply { more: format!("Allow: {}\r\n", if get { "POST" } else { "GET" }), ..Reply::error(405, "Commands are sent with POST, and what plays is read with GET") }
    }
    /// The data of an answer, alone.
    async fn told(&self, order: Order) -> Reply {
        let answer = self.line.ask(order).await;
        match &answer.data {
            Some(data) if answer.ok => Reply::json(200, data),
            _ => Reply::json(409, &answer),
        }
    }

    /// The Model Context Protocol: the revision without a handshake, and those before it.
    async fn assistant(&self, r: &Request) -> Reply {
        let failed = |status, id: &Value, code: i32, text: &str, data: Option<Value>| {
            let mut error = json!({ "code": code, "message": text });
            if let Some(data) = data {
                error["data"] = data
            }
            Reply::json(status, &json!({ "jsonrpc": "2.0", "id": id, "error": error }))
        };
        let Ok(message) = serde_json::from_slice::<Value>(&r.body) else { return failed(400, &Value::Null, -32700, "Parse error", None) };
        let (id, method, params) = (&message["id"], message["method"].as_str().unwrap_or_default(), &message["params"]);
        if message["jsonrpc"] != "2.0" || method.is_empty() {
            return failed(400, &Value::Null, -32600, "Invalid request", None);
        }
        if !(id.is_string() || id.is_number()) {
            return Reply { body: String::new(), ..Reply::json(202, &()) };
        }
        let header = r.header("mcp-protocol-version");
        let meta = params["_meta"]["io.modelcontextprotocol/protocolVersion"].as_str();
        // An older one says its version only in the first message, and may leave the header out.
        let modern = meta.is_some() || header.is_some_and(|h| h == SPOKEN[0] || !SPOKEN.contains(&h));
        if modern {
            let wanted = meta.or(header).unwrap_or_default();
            if !SPOKEN.contains(&wanted) {
                return failed(400, id, -32022, "Unsupported protocol version", Some(json!({ "supported": SPOKEN, "requested": wanted })));
            }
            let name = r.header("mcp-name").map(unwrap_header);
            let right = header == meta && r.header("mcp-method") == Some(method) && (method != "tools/call" || name.as_deref() == params["name"].as_str());
            if !right {
                return failed(400, id, -32020, "Header mismatch", None);
            }
        }
        let server = json!({ "name": "rustify", "title": "Rustify", "version": updater::CURRENT_VERSION });
        const ABOUT: &str = "Controls the music player Rustify on this computer.";
        let mut result = match method {
            "initialize" if !modern => {
                let wanted = params["protocolVersion"].as_str().filter(|v| SPOKEN[1..].contains(v));
                json!({ "protocolVersion": wanted.unwrap_or(SPOKEN[1]), "capabilities": { "tools": {} }, "serverInfo": server, "instructions": ABOUT })
            }
            "ping" => json!({}),
            "server/discover" => json!({
                "supportedVersions": SPOKEN, "capabilities": { "tools": {} }, "instructions": ABOUT,
                "_meta": { "io.modelcontextprotocol/serverInfo": server },
            }),
            "tools/list" => json!({ "tools": tools() }),
            "tools/call" => {
                let tool = params["name"].as_str().unwrap_or_default().replace('_', "-");
                if !assistants(&tool) {
                    return failed(if modern { 400 } else { 200 }, id, -32602, "Unknown tool", None);
                }
                let given = |key: &str| said(&params["arguments"][key]);
                let answer = match Order::parse(&tool, &given("value").unwrap_or_default(), given("kind").as_deref().and_then(Kind::parse)) {
                    Ok(order) => self.line.ask(order).await,
                    Err(e) => Answer::no(e),
                };
                let text = match (&answer.data, answer.message.as_str()) {
                    (Some(data), _) => data.to_string(),
                    (None, "") => "Done".into(),
                    (None, message) => message.to_owned(),
                };
                json!({ "content": [{ "type": "text", "text": text }], "isError": !answer.ok })
            }
            _ => return failed(if modern { 404 } else { 200 }, id, -32601, "Method not found", None),
        };
        if modern {
            result["resultType"] = "complete".into();
            if method != "tools/call" {
                result["ttlMs"] = 3_600_000.into();
                result["cacheScope"] = "public".into()
            }
        }
        Reply::json(200, &json!({ "jsonrpc": "2.0", "id": id, "result": result }))
    }
}
/// Versions of the protocol, the newest first. That one has no handshake.
const SPOKEN: [&str; 4] = ["2026-07-28", "2025-11-25", "2025-06-18", "2025-03-26"];

/// A word or a number of a message.
fn said(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(on) => Some(if *on { "on" } else { "off" }.into()),
        _ => None,
    }
}
/// A header value that may be wrapped because of the letters in it.
fn unwrap_header(value: &str) -> String {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let inner = value.strip_prefix("=?base64?").and_then(|v| v.strip_suffix("?="));
    let read = inner.and_then(|v| STANDARD.decode(v).ok()).and_then(|b| String::from_utf8(b).ok());
    read.unwrap_or_else(|| value.to_owned())
}
/// What a request can order.
fn commands() -> impl Iterator<Item = &'static (&'static str, &'static str, &'static str)> {
    ORDERS.iter().filter(|o| !["events", "help"].contains(&o.0))
}
/// Whether an assistant is offered it: a search is what it plays by name anyway.
fn assistants(name: &str) -> bool {
    name != "play-search" && commands().any(|c| c.0 == name)
}
fn tools() -> Vec<Value> {
    commands()
        .filter(|c| assistants(c.0))
        .map(|(name, value, what)| {
            let mut fields = serde_json::Map::new();
            if !value.is_empty() {
                fields.insert("value".into(), json!({ "type": "string", "description": value }));
            }
            if ["play", "queue"].contains(name) {
                fields.insert("kind".into(), json!({ "type": "string", "enum": ["song", "album", "artist", "playlist"], "description": "What the name belongs to" }));
            }
            let needed: &[&str] = if value.is_empty() || value.starts_with('[') { &[] } else { &["value"] };
            json!({
                "name": name.replace('-', "_"),
                "description": what,
                "inputSchema": { "type": "object", "properties": fields, "required": needed, "additionalProperties": false },
                "annotations": { "readOnlyHint": (["devices", "now-playing"].contains(name)), "destructiveHint": (*name == "unlike"), "openWorldHint": false },
            })
        })
        .collect()
}
/// A small card with the song, for a browser source in OBS.
fn overlay() -> Reply {
    let nonce = random();
    let rules = format!(
        "Content-Security-Policy: default-src 'none'; connect-src 'self'; img-src https:; style-src 'unsafe-inline'; script-src 'nonce-{nonce}'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n"
    );
    Reply { status: 200, kind: "text/html", more: rules, body: include_str!("overlay.html").replace("{nonce}", &nonce) }
}

/// Buttons next to each other, in as many lines as they need. Returns the one that was pressed.
pub fn buttons(ui: &mut Ui, all: &[(&str, Icon)]) -> Option<usize> {
    let room = ui.available_width();
    let widths: Vec<f32> = all.iter().map(|b| button_width(ui, b.0, 14., 51., 0.).min(room)).collect();
    let at = flow(&widths, 8., room);
    let a = row(ui, 36. + 44. * at.last().map_or(0, |p| p.1) as f32);
    (0..all.len()).filter(|&n| pill(ui, all[n].0, sub(a, at[n].0, at[n].1 as f32 * 44., widths[n], 36.), all[n].0, Some(all[n].1), false)).last()
}
const SWITCH: &str = "Let other programs control Rustify";
const HOW: &str = "https://github.com/Davidonchik/rustify#control-from-other-programs";

impl Desk {
    pub fn control_settings(&mut self, ui: &mut Ui, q: &str) {
        if !settings_hit_any(q, &[SWITCH, "Other programs", "Stream Deck", "OBS", "API", "MCP"]) {
            return;
        }
        if !q.is_empty() {
            settings_mark()
        }
        let a = setting_row(ui, tr(SWITCH), 52.);
        if toggle_in(ui, a, tr(SWITCH), self.extra.control) {
            self.extra.control ^= true;
            self.save()
        }
        para(ui, tr("For Stream Deck, OBS, scripts and AI assistants on this computer. They need the key, and other computers have no access."));
        let port = if self.extra.control_port == 0 { PORT } else { self.extra.control_port };
        match self.v.api.status() {
            Status::Off => return,
            Status::Starting => {}
            Status::Taken => {
                para(ui, &tf("Another program uses the address 127.0.0.1:{port}.", &[("port", &port.to_string())]));
                ui.space(4.);
                if buttons(ui, &[(tr("Use another address"), Icon::Redo)]).is_some() {
                    // Another start is as likely to meet something else as the next number is.
                    self.extra.control_port = 20_000 + (uuid::Uuid::new_v4().as_u128() % 10_000) as u16;
                    self.save()
                }
            }
            Status::Ready => {
                let Some((port, key)) = self.v.api.door() else { return };
                let address = format!("http://127.0.0.1:{port}");
                para(ui, &tf("Ready at {address}", &[("address", &address)]));
                ui.space(4.);
                let all = [
                    (tr("Copy key"), Icon::Copy),
                    (tr("Copy link for OBS"), Icon::Broadcast),
                    (tr("Copy setup for AI assistants"), Icon::Sparkles),
                    (tr("New key"), Icon::Redo),
                ];
                let (text, said) = match buttons(ui, &all) {
                    Some(0) => (key, tr("Key copied")),
                    Some(1) => (format!("{address}/overlay?key={key}"), tr("Link copied")),
                    Some(2) => (assistant_setup(&address, &key), tr("Setup copied")),
                    Some(_) => {
                        self.v.api.renew();
                        ui.ctx.toast(Some(Icon::Check), tr("The old key no longer works"));
                        return;
                    }
                    None => (String::new(), ""),
                };
                if !text.is_empty() {
                    ui.ctx.copy_text(text);
                    ui.ctx.toast(Some(Icon::Copy), said)
                }
            }
        }
        ui.space(2.);
        ui.hyperlink(tr("How to use it"), HOW);
    }
}
/// What most assistants take as their settings.
fn assistant_setup(address: &str, key: &str) -> String {
    let all = json!({ "mcpServers": { "rustify": { "type": "http", "url": format!("{address}/mcp"), "headers": { "Authorization": format!("Bearer {key}") } } } });
    serde_json::to_string_pretty(&all).unwrap_or_default()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::orders::Office;

    pub fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
    }
    /// Sends a request and returns the number and the words of the answer.
    pub async fn send(port: u16, text: &str) -> (u16, String) {
        let mut line = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.unwrap();
        line.write_all(text.as_bytes()).await.unwrap();
        let mut all = String::new();
        tokio::time::timeout(Duration::from_secs(10), line.read_to_string(&mut all)).await.expect("in time").unwrap();
        let body = all.split_once("\r\n\r\n").map_or("", |a| a.1).to_owned();
        (all.split(' ').nth(1).and_then(|n| n.parse().ok()).unwrap_or(0), body)
    }
    fn request(method: &str, path: &str, port: u16, more: &str, body: &str) -> String {
        format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {}\r\n{more}\r\n{body}", body.len())
    }

    #[test]
    fn requests_are_taken_apart() {
        let r = read_head("POST /v1/volume?value=+5&a=b%20c+d&e HTTP/1.1\r\nHost: x\r\nX-Two:  y \r\n").unwrap();
        assert_eq!((r.method.as_str(), r.path.as_str(), r.asked("value"), r.asked("a"), r.asked("e")), ("POST", "/v1/volume", Some("+5"), Some("b c d"), Some("")));
        assert_eq!((r.header("host"), r.header("x-two")), (Some("x"), Some("y")));
        for bad in ["", "GET", "GET / HTTP/2", "GET http://a/ HTTP/1.1", "GET / HTTP/1.1\r\nno colon", "GET / HTTP/1.1\r\nHost : a", "GET / a HTTP/1.1"] {
            assert_eq!(read_head(bad), None, "{bad}");
        }
        assert_eq!((unescape("%C3%A9%"), unescape("%zz%2"), unescape("%é")), ("é%".into(), "%zz%2".into(), "%é".into()));
        let r = |more: &str| read_head(&format!("GET /?key=b HTTP/1.1\r\n{more}")).unwrap();
        assert_eq!((r("Authorization: bearer a").key(), r("Authorization: Basic a").key(), r("Authorization: é").key()), (Some("a"), Some("b"), Some("b")));
        assert!(same("abc", "abc") && !same("abc", "abd") && !same("abc", "ab"));
        assert_eq!((unwrap_header("play"), unwrap_header("=?base64?cGxheQ==?=")), ("play".into(), "play".into()));
        assert!(is_key(&random()) && random() != random());
    }
    #[tokio::test(flavor = "multi_thread")]
    async fn only_who_has_the_key_gets_in() {
        let (port, office) = (free_port(), Office::new());
        let shared = Arc::new(Mutex::new(Shared::default()));
        let task = tokio::spawn(serve(shared.clone(), port, false, office.line().clone()));
        let heard = office.answer_all();
        for _ in 0..400 {
            if shared.lock().unwrap().status == Status::Ready {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await
        }
        let key = shared.lock().unwrap().key.clone();
        assert!(is_key(&key));
        let auth = format!("Authorization: Bearer {key}\r\n");
        // Without the key, with a wrong one, under another name, and from a page on the web.
        let plain = |host: &str, more: &str| format!("POST /v1/next HTTP/1.1\r\nHost: {host}\r\n{more}\r\n");
        let own = format!("127.0.0.1:{port}");
        for (text, status) in [
            (plain(&own, ""), 401),
            (plain(&own, &format!("Authorization: Bearer {}\r\n", "A".repeat(KEY))), 401),
            (plain("evil.example", &auth), 403),
            (plain(&format!("evil.example:{port}"), &auth), 403),
            (plain("127.0.0.1", &auth), 403),
            (plain(&own, &format!("{auth}Host: evil.example\r\n")), 403),
            (plain(&own, &format!("{auth}Origin: https://evil.example\r\n")), 403),
            (plain(&own, &format!("{auth}Origin: null\r\n")), 403),
            (plain(&own, &format!("{auth}Origin: http://127.0.0.1:1\r\n")), 403),
            (request("GET", "/v1/next", port, &auth, ""), 405),
            (request("POST", "/v1/dance", port, &auth, ""), 404),
            (request("GET", "/../control.key", port, &auth, ""), 404),
            (request("POST", "/v1/volume", port, &auth, "loud"), 400),
            ("nonsense\r\n\r\n".into(), 400),
            (format!("POST /v1/next HTTP/1.1\r\nHost: {own}\r\n{auth}Content-Length: 9999999\r\n\r\n"), 413),
        ] {
            assert_eq!(send(port, &text).await.0, status, "{text}");
        }
        assert!(heard.try_recv().is_err(), "none of them reached the player");
        for (path, more, body) in [
            ("/v1/volume", "", r#"{"value": 40}"#),
            ("/v1/volume", "", "40"),
            ("/v1/volume?value=+5", "", ""),
            ("/v1/volume", "Origin: http://127.0.0.1:{port}\r\n", r#"{"value": "-5"}"#),
        ] {
            let more = more.replace("{port}", &port.to_string());
            assert_eq!(send(port, &request("POST", path, port, &format!("{auth}{more}"), body)).await.0, 200, "{path} {body}");
            assert_eq!(heard.recv_timeout(Duration::from_secs(5)), Ok("volume"));
        }
        let (status, state) = send(port, &request("GET", &format!("/v1/state?key={key}"), port, "", "")).await;
        assert!(status == 200 && state.contains(r#""title":"Water""#), "{state}");
        let (status, page) = send(port, &request("GET", &format!("/overlay?key={key}"), port, "", "")).await;
        assert!(status == 200 && !page.contains(&key) && !page.contains("{nonce}"));
        let all = send(port, &request("GET", "/v1", port, &auth, "")).await.1;
        assert!(all.contains("/v1/play-pause") && !all.contains(&key));
        // Events come until the listener leaves.
        let mut line = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.unwrap();
        line.write_all(request("GET", "/v1/events", port, &auth, "").as_bytes()).await.unwrap();
        let (mut text, mut part) = (String::new(), [0u8; 1024]);
        while !text.contains("event: state\ndata: {") {
            let n = tokio::time::timeout(Duration::from_secs(5), line.read(&mut part)).await.expect("in time").unwrap();
            assert!(n > 0, "{text}");
            text += &String::from_utf8_lossy(&part[..n])
        }
        task.abort();
        let _ = std::fs::remove_dir_all(key_file().parent().unwrap());
    }
    #[tokio::test(flavor = "multi_thread")]
    async fn assistants_of_both_eras_are_understood() {
        let office = Office::new();
        let house = House { port: 1, key: String::new(), line: office.line().clone() };
        let heard = office.answer_all();
        macro_rules! ask {
            ($headers:expr, $body:expr) => {{
                let headers: &[(&str, &str)] = &$headers;
                let headers = headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
                let reply = house.assistant(&Request { headers, body: $body.to_string().into_bytes(), ..Default::default() }).await;
                (reply.status, serde_json::from_str::<Value>(&reply.body).unwrap_or_default())
            }};
        }
        let old = |method: &str, params: Value| json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        let (status, hello) = ask!([], old("initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {} })));
        assert_eq!((status, &hello["result"]["protocolVersion"]), (200, &json!("2025-06-18")));
        assert_eq!(ask!([], old("initialize", json!({ "protocolVersion": "1.0" }))).1["result"]["protocolVersion"], "2025-11-25");
        assert_eq!(ask!([], json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).0, 202);
        let list = ask!([("mcp-protocol-version", "2025-06-18")], old("tools/list", json!({}))).1;
        let names: Vec<_> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"play_pause") && names.contains(&"now_playing") && !names.contains(&"events") && !names.contains(&"help"), "{names:?}");
        let said = ask!([], old("tools/call", json!({ "name": "now_playing" }))).1;
        assert!(said["result"]["content"][0]["text"].as_str().unwrap().contains("Water") && said["result"].get("resultType").is_none());
        assert_eq!(ask!([], old("tools/call", json!({ "name": "volume", "arguments": { "value": "loud" } }))).1["result"]["isError"], true);
        assert_eq!(ask!([], old("tools/call", json!({ "name": "volume", "arguments": { "value": 40 } }))).1["result"]["isError"], false);
        assert_eq!((heard.recv(), heard.recv()), (Ok("now"), Ok("volume")));
        assert_eq!(ask!([], old("tools/call", json!({ "name": "format_disk" }))).1["error"]["code"], -32602);
        assert_eq!(ask!([], old("resources/list", json!({}))).1["error"]["code"], -32601);
        // The revision without a handshake says everything in every message, and once more in the headers.
        let new = |method: &str, version: &str, name: &str| json!({ "jsonrpc": "2.0", "id": "a", "method": method, "params": { "name": name, "_meta": { "io.modelcontextprotocol/protocolVersion": version } } });
        let now = "2026-07-28";
        let (status, found) = ask!([("mcp-protocol-version", now), ("mcp-method", "server/discover")], new("server/discover", now, ""));
        assert_eq!((status, &found["result"]["resultType"], &found["result"]["supportedVersions"][0]), (200, &json!("complete"), &json!(now)));
        let (status, next) = ask!([("mcp-protocol-version", now), ("mcp-method", "tools/call"), ("mcp-name", "next")], new("tools/call", now, "next"));
        assert_eq!((status, &next["result"]["isError"], heard.recv()), (200, &json!(false), Ok("next")));
        let (status, wrong) = ask!([("mcp-protocol-version", now), ("mcp-method", "tools/call"), ("mcp-name", "pause")], new("tools/call", now, "next"));
        assert_eq!((status, &wrong["error"]["code"]), (400, &json!(-32020)));
        let (status, wrong) = ask!([("mcp-protocol-version", "1900-01-01"), ("mcp-method", "tools/list")], new("tools/list", "1900-01-01", ""));
        assert_eq!((status, &wrong["error"]["code"]), (400, &json!(-32022)));
        assert_eq!(ask!([("mcp-protocol-version", now), ("mcp-method", "prompts/list")], new("prompts/list", now, "")).0, 404);
        assert_eq!(ask!([], "nonsense").0, 400);
        assert!(heard.try_recv().is_err());
    }
}
