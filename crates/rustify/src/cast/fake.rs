//! A speaker made up for tests. It answers on this computer alone, fetches what it is told to, and plays it on paper.
use super::{airplay, find};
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
    /// How long it thinks about how loud it is, and how often it was asked.
    pub thinks: Duration,
    pub asked: usize,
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
        find::ONLY.lock().unwrap().push((find::Kind::Upnp, me.ssdp));
        me
    }
    pub fn room(&self) -> MutexGuard<'_, Room> {
        self.room.lock().unwrap()
    }
    /// It is unplugged.
    pub fn vanish(&self) {
        self.over.store(true, Relaxed);
        find::ONLY.lock().unwrap().retain(|a| a.1 != self.ssdp);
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
        "/av" | "/rc" | "/cm" => {
            if action == "GetVolume" {
                let thinks = {
                    let mut room = room.lock().unwrap();
                    room.asked += 1;
                    room.thinks
                };
                std::thread::sleep(thinks)
            }
            order(&action, &body, room).map(|values| format!("<s:Envelope xmlns:s=\"x\"><s:Body><u:{action}Response xmlns:u=\"y\">{values}</u:{action}Response></s:Body></s:Envelope>"))
        }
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

/// One with AirPlay.
#[derive(Default)]
pub struct Den {
    /// What it was told to do, in turn.
    pub orders: Vec<String>,
    pub title: String,
    pub level: Option<f32>,
    /// What came, by its place in the stream, and which place is heard at what time.
    pub sound: std::collections::BTreeMap<u32, Vec<i16>>,
    pub sync: Option<(u32, Instant)>,
    /// What comes from before this place is thrown away.
    since: u32,
    pub times: u32,
    /// It lost a packet and asks for it.
    pub again: bool,
    pub got_again: u32,
    /// It only talks with devices of its maker.
    pub shut: bool,
    /// It cannot ask what time it is.
    pub cut_off: bool,
    line: Option<TcpStream>,
}
impl Den {
    /// The frame that is heard now, if the sound of it came.
    pub fn heard(&self) -> Option<u32> {
        let (stamp, at) = self.sync?;
        let n = stamp.wrapping_add(at.elapsed().as_millis() as u32 * 441 / 10);
        let (first, sound) = self.sound.range(..=n).next_back()?;
        (n - first < sound.len() as u32 / 2).then_some(n)
    }
    /// Somebody else plays on it, so it hangs up.
    pub fn hang_up(&mut self) {
        if let Some(line) = self.line.take() {
            let _ = line.shutdown(std::net::Shutdown::Both);
        }
    }
}
pub struct FakeAirPlay {
    pub den: Arc<Mutex<Den>>,
    mdns: SocketAddr,
    line: SocketAddr,
    over: Arc<AtomicBool>,
}
impl FakeAirPlay {
    pub fn new(name: &str) -> Self {
        let (den, over): (Arc<Mutex<Den>>, Arc<AtomicBool>) = Default::default();
        let rtsp = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mdns = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        mdns.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
        let me = Self { den: den.clone(), mdns: mdns.local_addr().unwrap(), line: rtsp.local_addr().unwrap(), over: over.clone() };
        let answer = known(&format!("0123456789{:02}@{name}", name.len()), me.line.port());
        let gone = over.clone();
        std::thread::spawn(move || {
            let mut buffer = [0; 2000];
            while !gone.load(Relaxed) {
                if let Ok((n, who)) = mdns.recv_from(&mut buffer) {
                    if buffer[..n].windows(5).any(|w| w == b"_raop") {
                        let _ = mdns.send_to(&answer, who);
                    }
                }
            }
        });
        std::thread::spawn(move || {
            for guest in rtsp.incoming() {
                if over.load(Relaxed) {
                    break;
                }
                let den = den.clone();
                std::thread::spawn(move || guest.ok().and_then(|g| listen(g, &den)));
            }
        });
        find::ONLY.lock().unwrap().push((find::Kind::AirPlay, me.mdns));
        me
    }
    pub fn den(&self) -> MutexGuard<'_, Den> {
        self.den.lock().unwrap()
    }
}
impl Drop for FakeAirPlay {
    fn drop(&mut self) {
        self.over.store(true, Relaxed);
        find::ONLY.lock().unwrap().retain(|a| a.1 != self.mdns);
        self.den().hang_up();
        let _ = TcpStream::connect(self.line);
    }
}
/// What mDNS says of it, with every name written out.
fn known(name: &str, port: u16) -> Vec<u8> {
    let labels = |all: &[&str]| all.iter().flat_map(|l| std::iter::once(l.len() as u8).chain(l.bytes())).chain([0]).collect::<Vec<u8>>();
    let raop = ["_raop", "_tcp", "local"];
    let one = labels(&[name, raop[0], raop[1], raop[2]]);
    let txt: Vec<u8> = ["cn=0,1", "et=0,1", "md=0,1,2", "tp=UDP", "pw=false"].iter().flat_map(|t| std::iter::once(t.len() as u8).chain(t.bytes())).collect();
    let mut out = vec![0, 0, 0x84, 0, 0, 0, 0, 4, 0, 0, 0, 0];
    for (who, kind, data) in [
        (labels(&raop), 12u16, one.clone()),
        (one.clone(), 33, [vec![0, 0, 0, 0], port.to_be_bytes().to_vec(), labels(&["den", "local"])].concat()),
        (one, 16, txt),
        (labels(&["den", "local"]), 1, vec![127, 0, 0, 1]),
    ] {
        out.extend(who);
        out.extend(kind.to_be_bytes());
        out.extend([0x80, 1, 0, 0, 0, 120]);
        out.extend((data.len() as u16).to_be_bytes());
        out.extend(data)
    }
    out
}
fn listen(guest: TcpStream, den: &Arc<Mutex<Den>>) -> Option<()> {
    let mut read = BufReader::new(guest.try_clone().ok()?);
    let mut guest = guest;
    let over: Arc<AtomicBool> = Default::default();
    den.lock().ok()?.line = guest.try_clone().ok();
    let mut serve = || -> Option<()> {
        loop {
            let mut first = String::new();
            read.read_line(&mut first).ok().filter(|n| *n > 0)?;
            let mut heads = HashMap::new();
            loop {
                let mut line = String::new();
                read.read_line(&mut line).ok()?;
                let Some((k, v)) = line.trim().split_once(':') else { break };
                heads.insert(k.to_lowercase(), v.trim().to_owned());
            }
            let mut body = vec![0; heads.get("content-length").and_then(|n| n.parse().ok()).unwrap_or(0)];
            read.read_exact(&mut body).ok()?;
            let method = first.split(' ').next()?.to_owned();
            let mut d = den.lock().ok()?;
            let kind = heads.get("content-type").cloned().unwrap_or_default();
            d.orders.push(if kind.is_empty() { method.clone() } else { format!("{method} {kind}") });
            let (mut more, mut out) = (String::new(), String::new());
            let mut status = "200 OK";
            match method.as_str() {
                "ANNOUNCE" if d.shut => status = "403 Forbidden",
                "ANNOUNCE" => assert!(String::from_utf8_lossy(&body).contains("AppleLossless") && !String::from_utf8_lossy(&body).contains("rsaaeskey")),
                "SETUP" => {
                    let port = |name: &str| heads["transport"].split(';').find_map(|p| p.strip_prefix(name)?.parse::<u16>().ok()).unwrap();
                    let ports = hear(den.clone(), over.clone(), port("control_port="), port("timing_port="));
                    more = format!("Session: 7\r\nTransport: RTP/AVP/UDP;unicast;mode=record;server_port={};control_port={};timing_port={}\r\n", ports[0], ports[1], ports[2])
                }
                "RECORD" | "FLUSH" => {
                    assert_eq!(heads["session"], "7");
                    d.sound.clear();
                    d.since = heads.get("rtp-info").and_then(|i| i.split("rtptime=").nth(1)?.parse().ok()).unwrap_or(0);
                    d.sync = None
                }
                "GET_PARAMETER" => {
                    out = "volume: -15.000000\r\n".into();
                    more = "Content-Type: text/parameters\r\n".into()
                }
                "SET_PARAMETER" if kind == "text/parameters" => {
                    let text = String::from_utf8_lossy(&body);
                    d.level = text.trim().strip_prefix("volume: ").and_then(|v| v.parse().ok()).or(d.level)
                }
                "SET_PARAMETER" if kind.contains("dmap") => {
                    let at = body.windows(4).position(|w| w == b"minm")? + 4;
                    let n = u32::from_be_bytes(body[at..at + 4].try_into().ok()?) as usize;
                    d.title = String::from_utf8_lossy(&body[at + 4..at + 4 + n]).into_owned()
                }
                _ => {}
            }
            drop(d);
            write!(guest, "RTSP/1.0 {status}\r\nCSeq: {}\r\n{more}Content-Length: {}\r\n\r\n{out}", heads["cseq"], out.len()).ok()?
        }
    };
    let done = serve();
    over.store(true, Relaxed);
    done
}
/// The sound, the clock, and what was lost.
fn hear(den: Arc<Mutex<Den>>, over: Arc<AtomicBool>, control_to: u16, time_to: u16) -> [u16; 3] {
    let sockets = [0; 3].map(|_| UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap());
    let ports = [0, 1, 2].map(|n: usize| sockets[n].local_addr().unwrap().port());
    for s in &sockets {
        s.set_nonblocking(true).unwrap()
    }
    std::thread::spawn(move || {
        let [sound, control, time] = sockets;
        let mut buffer = [0; 4000];
        let (mut asked, mut last): (Option<Instant>, _) = (None, None);
        let number = |b: &[u8], at: usize| u32::from_be_bytes(b[at..at + 4].try_into().unwrap());
        while !over.load(Relaxed) {
            while let Ok((n, _)) = sound.recv_from(&mut buffer) {
                let mut d = den.lock().unwrap();
                if std::mem::take(&mut d.again) {
                    let _ = control.send_to(&[&[0x80, 0xd5, 0, 1], &buffer[2..4], &[0, 1]].concat(), ("127.0.0.1", control_to));
                    continue;
                }
                // Those that did not get through are asked for, as a real one does.
                let seq = u16::from_be_bytes([buffer[2], buffer[3]]);
                let missed = last.replace(seq).map_or(0, |l: u16| seq.wrapping_sub(l).wrapping_sub(1));
                if (1..500).contains(&missed) {
                    let _ = control.send_to(&[&[0x80, 0xd5, 0, 1][..], &seq.wrapping_sub(missed).to_be_bytes(), &missed.to_be_bytes()].concat(), ("127.0.0.1", control_to));
                }
                let heard = airplay::unpack(&buffer[12..n]).expect("sound that can be read");
                if number(&buffer, 4).wrapping_sub(d.since) as i32 >= 0 {
                    d.sound.insert(number(&buffer, 4), heard);
                }
            }
            while let Ok((n, _)) = control.recv_from(&mut buffer) {
                let mut d = den.lock().unwrap();
                if n == 20 && buffer[1] == 0xd4 {
                    d.sync = Some((number(&buffer, 4), Instant::now()))
                } else if buffer[1] == 0xd6 && number(&buffer, 8).wrapping_sub(d.since) as i32 >= 0 {
                    d.sound.insert(number(&buffer, 8), airplay::unpack(&buffer[16..n]).expect("the same sound"));
                    d.got_again += 1
                }
            }
            while let Ok((n, _)) = time.recv_from(&mut buffer) {
                if n == 32 && buffer[1] == 0xd3 && buffer[8..16] == [9; 8] {
                    den.lock().unwrap().times += 1
                }
            }
            if asked.is_none_or(|a| a.elapsed() > Duration::from_millis(500)) && !den.lock().unwrap().cut_off {
                asked = Some(Instant::now());
                let mut out = [0; 32];
                (out[0], out[1], out[3]) = (0x80, 0xd2, 7);
                out[24..].fill(9);
                let _ = time.send_to(&out, ("127.0.0.1", time_to));
            }
            std::thread::sleep(Duration::from_millis(4))
        }
    });
    ports
}
