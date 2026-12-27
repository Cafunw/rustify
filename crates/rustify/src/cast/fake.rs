//! A speaker made up for tests. It answers on this computer alone, fetches what it is told to, and plays it on paper.
use super::find;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// What it is up to.
#[derive(Default)]
pub struct Room {
    pub url: String,
    pub title: String,
    /// What it fetched, up to a megabyte, and as what it came.
    pub got: Vec<u8>,
    pub kind: String,
    /// Every order, in turn.
    pub orders: Vec<String>,
    pub volume: u32,
    /// Its place when it was told last, in ms, and since when it plays from there.
    base: u64,
    since: Option<Instant>,
    paused: bool,
    length: u64,
    /// It never gets to the file, as with a firewall between.
    pub cut_off: bool,
    /// It takes no song.
    pub picky: bool,
    /// It plays something of somebody else.
    pub taken: bool,
}
impl Room {
    /// Until it has filled its buffer.
    const SLOW: Duration = Duration::from_millis(260);

    pub fn place(&self) -> u64 {
        let on = self.since.map_or(0, |s| s.elapsed().saturating_sub(Self::SLOW).as_millis() as u64);
        (self.base + on).min(self.length)
    }
    pub fn state(&self) -> &'static str {
        match self.since {
            _ if self.cut_off && !self.url.is_empty() => "TRANSITIONING",
            _ if self.paused => "PAUSED_PLAYBACK",
            Some(s) if s.elapsed() < Self::SLOW => "TRANSITIONING",
            Some(_) if self.place() < self.length => "PLAYING",
            _ => "STOPPED",
        }
    }
    pub fn is_playing(&self) -> bool {
        self.state() == "PLAYING"
    }
    /// Somebody presses a button on it.
    pub fn press_pause(&mut self) {
        (self.base, self.since, self.paused) = (self.place(), None, true)
    }
    pub fn press_play(&mut self) {
        (self.since, self.paused) = (Some(Instant::now()), false)
    }
    /// It gets to the last moments of the song.
    pub fn jump_near_end(&mut self, left: u64) {
        self.base = self.length.saturating_sub(left);
        self.since = Some(Instant::now() - Self::SLOW)
    }
}
pub struct Fake {
    pub room: Arc<Mutex<Room>>,
    http: SocketAddr,
    ssdp: SocketAddr,
    over: Arc<AtomicBool>,
}
impl Fake {
    pub fn new(name: &str, model: &str) -> Self {
        let room = Arc::new(Mutex::new(Room { volume: 24, ..Default::default() }));
        let over: Arc<AtomicBool> = Default::default();
        let http = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let ssdp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let me = Self { room: room.clone(), http: http.local_addr().unwrap(), ssdp: ssdp.local_addr().unwrap(), over: over.clone() };
        let about = DESCRIPTION.replace("NAME", name).replace("MODEL", model).replace("ID", &format!("uuid:{name}"));
        let (gone, place) = (over.clone(), me.http);
        std::thread::spawn(move || {
            for guest in http.incoming() {
                if gone.load(Relaxed) {
                    break;
                }
                let (about, room) = (about.clone(), room.clone());
                std::thread::spawn(move || guest.ok().and_then(|g| answer(g, &about, &room)));
            }
        });
        ssdp.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
        std::thread::spawn(move || {
            let mut buffer = [0; 2000];
            while !over.load(Relaxed) {
                if let Ok((n, who)) = ssdp.recv_from(&mut buffer) {
                    if buffer[..n].starts_with(b"M-SEARCH") {
                        let _ = ssdp.send_to(format!("HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=1800\r\nEXT:\r\nLOCATION: http://{place}/device.xml\r\nST: x\r\n\r\n").as_bytes(), who);
                    }
                }
            }
        });
        find::ONLY.lock().unwrap().push(me.ssdp);
        me
    }
    pub fn at(&self) -> String {
        format!("http://{}/device.xml", self.http)
    }
    pub fn room(&self) -> MutexGuard<'_, Room> {
        self.room.lock().unwrap()
    }
    /// It is unplugged.
    pub fn vanish(&self) {
        self.over.store(true, Relaxed);
        find::ONLY.lock().unwrap().retain(|a| *a != self.ssdp);
        let _ = TcpStream::connect(self.http);
    }
}
impl Drop for Fake {
    fn drop(&mut self) {
        self.vanish()
    }
}

const DESCRIPTION: &str = "<?xml version=\"1.0\"?><root xmlns=\"urn:schemas-upnp-org:device-1-0\"><device><deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType><friendlyName>NAME</friendlyName><manufacturer></manufacturer><modelName>MODEL</modelName><UDN>ID</UDN><serviceList><service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType><SCPDURL>/av.xml</SCPDURL><controlURL>/av</controlURL></service><service><serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType><SCPDURL>/rc.xml</SCPDURL><controlURL>/rc</controlURL></service><service><serviceType>urn:schemas-upnp-org:service:ConnectionManager:1</serviceType><SCPDURL>/cm.xml</SCPDURL><controlURL>/cm</controlURL></service></serviceList></device></root>";

fn value(xml: &str, name: &str) -> String {
    let inner = xml.split_once(&format!("<{name}>")).and_then(|(_, x)| x.split_once(&format!("</{name}>"))).map_or("", |x| x.0);
    inner.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}
fn answer(guest: TcpStream, about: &str, room: &Arc<Mutex<Room>>) -> Option<()> {
    guest.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut read = BufReader::new(guest.try_clone().ok()?);
    let mut first = String::new();
    read.read_line(&mut first).ok()?;
    let mut heads = HashMap::new();
    loop {
        let mut line = String::new();
        read.read_line(&mut line).ok()?;
        let Some((k, v)) = line.trim().split_once(':') else { break };
        heads.insert(k.to_lowercase(), v.trim().to_owned());
    }
    let mut body = vec![0; heads.get("content-length").and_then(|n| n.parse().ok()).unwrap_or(0)];
    read.read_exact(&mut body).ok()?;
    let body = String::from_utf8(body).ok()?;
    let path = first.split(' ').nth(1)?.to_owned();
    let action = heads.get("soapaction").and_then(|a| a.trim_matches('"').rsplit('#').next().map(str::to_owned)).unwrap_or_default();
    let out = match path.as_str() {
        "/device.xml" => Some(about.to_owned()),
        "/rc.xml" => Some("<scpd><serviceStateTable><stateVariable><name>Volume</name><allowedValueRange><minimum>0</minimum><maximum>60</maximum></allowedValueRange></stateVariable></serviceStateTable></scpd>".to_owned()),
        "/av" | "/rc" | "/cm" => order(&action, &body, room).map(|values| format!("<s:Envelope xmlns:s=\"x\"><s:Body><u:{action}Response xmlns:u=\"y\">{values}</u:{action}Response></s:Body></s:Envelope>")),
        _ => None,
    };
    let mut guest = guest;
    let (status, out) = out.map_or(("500 Internal Server Error", String::new()), |o| ("200 OK", o));
    write!(guest, "HTTP/1.1 {status}\r\nContent-Type: text/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len()).ok()
}
fn order(action: &str, body: &str, shared: &Arc<Mutex<Room>>) -> Option<String> {
    let mut room = shared.lock().unwrap();
    if !action.starts_with("Get") {
        room.orders.push(action.to_owned())
    }
    Some(match action {
        "GetProtocolInfo" => "<Source></Source><Sink>http-get:*:audio/mpeg:*,http-get:*:audio/x-wav:*,http-get:*:audio/flac:*</Sink>".into(),
        "GetVolume" => format!("<CurrentVolume>{}</CurrentVolume>", room.volume),
        "SetVolume" => {
            room.volume = value(body, "DesiredVolume").parse().ok()?;
            String::new()
        }
        "SetAVTransportURI" => {
            if room.picky {
                return None;
            }
            let meta = value(body, "CurrentURIMetaData");
            room.url = value(body, "CurrentURI");
            room.title = value(&meta, "dc:title");
            room.length = meta.split_once("duration=\"")?.1.split(['"', '.']).next()?.split(':').fold(0, |s, p| s * 60 + p.parse::<u64>().unwrap_or(0)) * 1000;
            (room.base, room.since, room.paused, room.taken) = (0, None, false, false);
            if !room.cut_off {
                let (url, shared) = (room.url.clone(), shared.clone());
                std::thread::spawn(move || fetch(&url, &shared));
            }
            String::new()
        }
        "Play" => {
            room.press_play();
            String::new()
        }
        "Pause" => {
            room.press_pause();
            String::new()
        }
        "Stop" => {
            (room.since, room.paused, room.base) = (None, false, 0);
            String::new()
        }
        "Seek" => {
            room.base = value(body, "Target").split(':').fold(0, |s, p| s * 60 + p.parse::<u64>().unwrap_or(0)) * 1000;
            room.since = room.since.map(|_| Instant::now());
            String::new()
        }
        "GetTransportInfo" => format!("<CurrentTransportState>{}</CurrentTransportState><CurrentSpeed>1</CurrentSpeed>", if room.taken { "PLAYING" } else { room.state() }),
        "GetPositionInfo" => {
            let s = room.place() / 1000;
            let url = if room.taken { "http://192.0.2.7/radio.mp3" } else { &room.url };
            format!("<Track>1</Track><TrackURI>{url}</TrackURI><RelTime>{}:{:02}:{:02}</RelTime>", s / 3600, s / 60 % 60, s % 60)
        }
        _ => return None,
    })
}
fn fetch(url: &str, room: &Mutex<Room>) -> Option<()> {
    let (host, path) = url.strip_prefix("http://")?.split_once('/')?;
    let mut s = TcpStream::connect(host).ok()?;
    write!(s, "GET /{path} HTTP/1.1\r\nHost: {host}\r\nRange: bytes=0-1048575\r\n\r\n").ok()?;
    let mut all = Vec::new();
    s.read_to_end(&mut all).ok()?;
    let end = all.windows(4).position(|w| w == b"\r\n\r\n")? + 4;
    let head = String::from_utf8_lossy(&all[..end]).into_owned();
    let mut room = room.lock().ok()?;
    room.kind = head.lines().find_map(|l| l.strip_prefix("Content-Type: "))?.to_owned();
    room.got = all[end..].to_vec();
    Some(())
}
