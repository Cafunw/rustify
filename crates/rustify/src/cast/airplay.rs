//! Speakers with AirPlay in its first form, as PulseAudio and PipeWire play on them too: the sound is sent to them as
//! it is, bit by bit, and they are told when to play it. Those that only take it encrypted need keys of Apple, which
//! nobody else has, so they are not offered.
use super::{Found, How, Look, Song, Speaker, State, Trouble};
use rustify_player::Pcm;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

const RATE: u32 = 44_100;
/// Frames in a packet.
const PACKET: usize = 352;
/// So much is always on its way: two seconds, as every one of these speakers knows it.
const AHEAD: u64 = 88_200;
/// Packets that can be asked for once more.
const KEPT: usize = 400;

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub at: SocketAddr,
    /// It shows names, covers and how far a song is.
    shows: [bool; 3],
}
/// `name` is what mDNS calls it: a number and what the listener calls it. `None` for one that wants more than this.
pub fn found(name: &str, at: SocketAddr, txt: &[(String, String)]) -> Option<Found> {
    let value = |k: &str| txt.iter().find(|t| t.0 == k).map(|t| t.1.as_str());
    let has = |k: &str, what: &str, usual: bool| value(k).map_or(usual, |v| v.split(',').any(|x| x.trim() == what));
    // Not encrypted, in the codec that all of them know, over UDP, and without a password.
    let open = has("et", "0", true) && has("cn", "1", true) && value("tp").is_none_or(|t| t.to_uppercase().contains("UDP"));
    if !open || value("pw").is_some_and(|p| p.eq_ignore_ascii_case("true")) {
        return None;
    }
    let (id, name) = name.split_once('@').unwrap_or((name, name));
    let short = |s: &str| s.chars().filter(|c| !c.is_control()).take(80).collect::<String>();
    let shows = ["0", "1", "2"].map(|n| has("md", n, false));
    Some(Found { id: format!("airplay:{}", short(id)), name: short(name), about: "AirPlay".into(), how: How::AirPlay(Device { at, shows }) })
}

struct Answer {
    status: u32,
    heads: Vec<(String, String)>,
    body: Vec<u8>,
}
impl Answer {
    fn head(&self, name: &str) -> Option<&str> {
        self.heads.iter().find(|h| h.0.eq_ignore_ascii_case(name)).map(|h| h.1.as_str())
    }
    /// One of the ports in the answer about the ways of the sound.
    fn port(&self, name: &str) -> Option<u16> {
        self.head("Transport")?.split(';').find_map(|p| p.trim().strip_prefix(name)?.strip_prefix('=')?.parse().ok())
    }
}
/// The line on which it is told what to do.
struct Line {
    read: BufReader<TcpStream>,
    url: String,
    /// What this computer is called on it.
    me: String,
    session: Option<String>,
    count: u32,
}
impl Line {
    fn ask(&mut self, method: &str, heads: &[(&str, String)], body: &[u8]) -> Result<Answer, Trouble> {
        self.count += 1;
        let url = if method == "OPTIONS" { "*" } else { &self.url };
        let mut out = format!("{method} {url} RTSP/1.0\r\nCSeq: {}\r\nUser-Agent: Rustify/1.0\r\nClient-Instance: {}\r\nDACP-ID: {}\r\n", self.count, self.me, self.me);
        if let Some(s) = &self.session {
            out.push_str(&format!("Session: {s}\r\n"))
        }
        for (k, v) in heads {
            out.push_str(&format!("{k}: {v}\r\n"))
        }
        if !body.is_empty() {
            out.push_str(&format!("Content-Length: {}\r\n", body.len()))
        }
        out.push_str("\r\n");
        let mut bytes = out.into_bytes();
        bytes.extend(body);
        self.read.get_mut().write_all(&bytes).map_err(|_| Trouble::Gone)?;
        self.answer().ok_or(Trouble::Gone).and_then(|a| match a.status {
            200 => Ok(a),
            // It plays for somebody else.
            453 => Err(Trouble::Busy),
            401 | 403 | 470 => Err(Trouble::Locked),
            _ => Err(Trouble::Refused),
        })
    }
    fn answer(&mut self) -> Option<Answer> {
        let mut line = String::new();
        let mut next = |read: &mut BufReader<TcpStream>| {
            line.clear();
            let n = read.by_ref().take(4096).read_line(&mut line).ok()?;
            (n > 0).then(|| line.trim_end().to_owned())
        };
        let first = next(&mut self.read)?;
        let status = first.strip_prefix("RTSP/1.")?.split(' ').nth(1)?.parse().ok()?;
        let mut heads = Vec::new();
        while let Some(l) = next(&mut self.read).filter(|l| !l.is_empty()) {
            if let Some((k, v)) = l.split_once(':').filter(|_| heads.len() < 60) {
                heads.push((k.trim().to_owned(), v.trim().to_owned()))
            }
        }
        let mut a = Answer { status, heads, body: Vec::new() };
        let len = a.head("Content-Length").and_then(|n| n.parse::<usize>().ok()).unwrap_or(0).min(64 * 1024);
        a.body = vec![0; len];
        self.read.read_exact(&mut a.body).ok()?;
        Some(a)
    }
    /// Whether the speaker hung up, which it does when somebody else plays on it.
    fn is_cut(&self) -> bool {
        let s = self.read.get_ref();
        let _ = s.set_nonblocking(true);
        let cut = match s.peek(&mut [0]) {
            Ok(n) => n == 0,
            Err(e) => e.kind() != std::io::ErrorKind::WouldBlock,
        };
        let _ = s.set_nonblocking(false);
        cut
    }
}

/// The time of day as the speakers count it, in seconds and parts of them.
fn ntp() -> [u8; 8] {
    let t = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    let secs = (t.as_secs() + 2_208_988_800) as u32;
    let part = ((t.subsec_nanos() as u64) << 32) / 1_000_000_000;
    let mut out = [0; 8];
    out[..4].copy_from_slice(&secs.to_be_bytes());
    out[4..].copy_from_slice(&(part as u32).to_be_bytes());
    out
}
/// Packs samples the way Apple Lossless does with those it cannot make smaller: a few bits, and then all of them.
fn frame(sound: &[i16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(sound.len() * 2 + 4);
    let (mut held, mut bits) = (0u32, 0);
    let mut put = |value: u32, n: u32| {
        held = held << n | value;
        bits += n;
        while bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
            held &= (1 << bits) - 1
        }
    };
    // Two channels, nothing special, and not packed any further.
    for (value, n) in [(1, 3), (0, 8), (0, 8), (0, 3), (1, 1)] {
        put(value, n)
    }
    for s in sound {
        put(*s as u16 as u32, 16)
    }
    put(7, 3);
    put(0, 7);
    out
}

/// What is sent, frame by frame.
struct Tape {
    song: Option<Pcm>,
    /// The next frame, counted from the first one ever sent, and what the speaker calls that first one.
    n: u64,
    first: u32,
    seq: u16,
    /// Since when it runs, and from which frame on.
    run: Option<(Instant, u64)>,
    /// Nothing was sent since it began to run.
    fresh: bool,
    synced: Instant,
    /// Where the song begins, and at which place in it, in ms.
    from: (u64, u64),
    /// The last of it was sent.
    end: Option<u64>,
    kept: VecDeque<(u16, Vec<u8>)>,
}
impl Tape {
    fn new(me: u64) -> Self {
        let now = Instant::now();
        Self { song: None, n: 0, first: me as u32, seq: (me >> 32) as u16, run: None, fresh: true, synced: now, from: (0, 0), end: None, kept: VecDeque::new() }
    }
    fn stamp(&self, n: u64) -> u32 {
        self.first.wrapping_add(n as u32)
    }
    /// The frame that is due now.
    fn due(&self, now: Instant) -> Option<u64> {
        self.run.map(|(t, n)| n + now.saturating_duration_since(t).as_micros() as u64 * RATE as u64 / 1_000_000)
    }
    /// How far the song is that is heard, in ms. Negative while it is on its way.
    fn heard(&self, now: Instant) -> Option<i64> {
        let n = self.due(now)? as i64 - AHEAD as i64 - self.from.0 as i64;
        Some(self.from.1 as i64 + n * 1000 / RATE as i64)
    }
    fn sync(&self, due: u64) -> Vec<u8> {
        let mut out = vec![if self.fresh { 0x90 } else { 0x80 }, 0xd4, 0, 7];
        out.extend(self.stamp(due).wrapping_sub(AHEAD as u32).to_be_bytes());
        out.extend(ntp());
        out.extend(self.stamp(due).to_be_bytes());
        out
    }
    fn packet(&mut self) -> Vec<u8> {
        let mut sound = [0i16; PACKET * 2];
        if let Some(song) = &mut self.song {
            let mut have = 0;
            while have < PACKET {
                let n = song.read(&mut sound[have * 2..]);
                if n == 0 {
                    self.song = None;
                    self.end = Some(self.n + have as u64);
                    break;
                }
                have += n
            }
        }
        let mut out = vec![0x80, if self.fresh { 0xe0 } else { 0x60 }];
        out.extend(self.seq.to_be_bytes());
        out.extend(self.stamp(self.n).to_be_bytes());
        out.extend(self.first.to_be_bytes());
        out.extend(frame(&sound));
        self.kept.push_back((self.seq, out.clone()));
        if self.kept.len() > KEPT {
            self.kept.pop_front();
        }
        (self.seq, self.n, self.fresh) = (self.seq.wrapping_add(1), self.n + PACKET as u64, false);
        out
    }
}

/// The three ways to the speaker, and what goes there.
struct Shared {
    tape: Mutex<Tape>,
    over: AtomicBool,
    /// How many times it asked what time it is. One that never does, does not get through to here.
    asked: AtomicU64,
}
/// How many packets go out in one turn, which is a quarter of a second.
const BURST: usize = 32;
fn send(shared: Arc<Shared>, sound: UdpSocket, control: UdpSocket, [sound_to, control_to]: [SocketAddr; 2]) {
    let _ = control.set_nonblocking(true);
    let mut buffer = [0; 256];
    while !shared.over.load(Relaxed) {
        let mut idle = true;
        if let Ok(mut tape) = shared.tape.lock() {
            let now = Instant::now();
            if let Some(due) = tape.due(now) {
                idle = false;
                if due > tape.n + AHEAD / 2 {
                    // The computer slept, and all of that is over.
                    (tape.run, tape.fresh) = (Some((now, tape.n)), true)
                }
                let due = tape.due(now).unwrap_or(due);
                if tape.fresh || now.duration_since(tape.synced) >= Duration::from_secs(1) {
                    tape.synced = now;
                    let _ = control.send_to(&tape.sync(due), control_to);
                }
                // What was held up goes out in parts, or the speaker would lose some of it.
                for _ in 0..BURST {
                    if tape.n > due {
                        break;
                    }
                    let packet = tape.packet();
                    let _ = sound.send_to(&packet, sound_to);
                }
                // After the last song there is only silence, and no need for that.
                if tape.end.is_some_and(|end| due > end + AHEAD + RATE as u64) {
                    tape.run = None
                }
            }
            while let Ok((n, who)) = control.recv_from(&mut buffer) {
                if n >= 8 && buffer[1] & 0x7f == 0x55 && who.ip() == control_to.ip() {
                    let (from, count) = (u16::from_be_bytes([buffer[4], buffer[5]]), u16::from_be_bytes([buffer[6], buffer[7]]));
                    for seq in (0..count.min(KEPT as u16)).map(|i| from.wrapping_add(i)) {
                        if let Some((_, packet)) = tape.kept.iter().find(|k| k.0 == seq) {
                            let _ = control.send_to(&[&[0x80, 0xd6, 0, 1], packet.as_slice()].concat(), control_to);
                        }
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(if idle { 40 } else { 5 }))
    }
}
/// Tells the speaker what time it is, by which it plays.
fn tell_time(shared: Arc<Shared>, socket: UdpSocket, to: SocketAddr) {
    let _ = socket.set_read_timeout(Some(Duration::from_millis(250)));
    let mut buffer = [0; 128];
    let mut knocked: Option<Instant> = None;
    while !shared.over.load(Relaxed) {
        // A firewall lets in who was spoken to before.
        if cfg!(windows) && knocked.is_none_or(|k| k.elapsed() > Duration::from_secs(20)) {
            knocked = Some(Instant::now());
            let _ = socket.send_to(&[0x80], to);
        }
        let Ok((n, who)) = socket.recv_from(&mut buffer) else { continue };
        if n >= 32 && buffer[1] & 0x7f == 0x52 && who.ip() == to.ip() {
            let now = ntp();
            let _ = socket.send_to(&[&[0x80, 0xd3, buffer[2], buffer[3], 0, 0, 0, 0], &buffer[24..32], &now, &ntp()].concat(), who);
            shared.asked.fetch_add(1, Relaxed);
        }
    }
}

/// A line that is open, with the sound next to it.
struct Session {
    line: Line,
    shared: Arc<Shared>,
}
impl Session {
    fn open(at: SocketAddr) -> Result<Self, Trouble> {
        let here = super::find::facing(at).ok_or(Trouble::Gone)?;
        let stream = TcpStream::connect_timeout(&at, Duration::from_secs(4)).map_err(|_| Trouble::Gone)?;
        let wait = Some(Duration::from_secs(6));
        let _ = (stream.set_read_timeout(wait), stream.set_write_timeout(wait), stream.set_nodelay(true));
        let id = uuid::Uuid::new_v4().as_u128();
        let number = id as u32;
        let mut line = Line { read: BufReader::new(stream), url: format!("rtsp://{here}/{number}"), me: format!("{:016X}", (id >> 64) as u64), session: None, count: 0 };
        line.ask("OPTIONS", &[], &[])?;
        let about = format!(
            "v=0\r\no=Rustify {number} 0 IN IP4 {here}\r\ns=Rustify\r\nc=IN IP4 {}\r\nt=0 0\r\nm=audio 0 RTP/AVP 96\r\na=rtpmap:96 AppleLossless\r\na=fmtp:96 {PACKET} 0 16 40 10 14 2 255 0 0 {RATE}\r\n",
            at.ip()
        );
        line.ask("ANNOUNCE", &[("Content-Type", "application/sdp".into())], about.as_bytes())?;
        let socket = || UdpSocket::bind((here, 0)).map_err(|_| Trouble::Blocked);
        let [sound, control, time] = [socket()?, socket()?, socket()?];
        let port = |s: &UdpSocket| s.local_addr().map_or(0, |a| a.port());
        let way = format!("RTP/AVP/UDP;unicast;interleaved=0-1;mode=record;control_port={};timing_port={}", port(&control), port(&time));
        let answer = line.ask("SETUP", &[("Transport", way)], &[])?;
        line.session = answer.head("Session").map(|s| s.split(';').next().unwrap_or(s).to_owned());
        let to = |name: &str| answer.port(name).map(|p| SocketAddr::new(at.ip(), p));
        let sound_to = to("server_port").ok_or(Trouble::Refused)?;
        let (control_to, time_to) = (to("control_port").unwrap_or(sound_to), to("timing_port").unwrap_or(sound_to));
        let tape = Tape::new((id >> 32) as u64);
        let place = format!("seq={};rtptime={}", tape.seq, tape.first);
        let shared = Arc::new(Shared { tape: Mutex::new(tape), over: AtomicBool::new(false), asked: AtomicU64::new(0) });
        let mut me = Self { line, shared: shared.clone() };
        let ours = shared.clone();
        std::thread::spawn(move || tell_time(ours, time, time_to));
        std::thread::spawn(move || send(shared, sound, control, [sound_to, control_to]));
        me.line.ask("RECORD", &[("Range", "npt=0-".into()), ("RTP-Info", place)], &[])?;
        Ok(me)
    }
    fn tape<R>(&self, f: impl FnOnce(&mut Tape) -> R) -> Option<R> {
        self.shared.tape.lock().ok().map(|mut t| f(&mut t))
    }
    fn set(&mut self, kind: &str, place: Option<u32>, body: &[u8]) -> Result<(), Trouble> {
        let mut heads = vec![("Content-Type", kind.to_owned())];
        heads.extend(place.map(|p| ("RTP-Info", format!("rtptime={p}"))));
        self.line.ask("SET_PARAMETER", &heads, body).map(|_| ())
    }
    /// Throws away what the speaker has and did not play yet.
    fn flush(&mut self) -> Result<(), Trouble> {
        let place = self.tape(|t| {
            t.run = None;
            t.kept.clear();
            (t.n > 0).then(|| format!("seq={};rtptime={}", t.seq, t.stamp(t.n)))
        });
        match place.flatten() {
            Some(place) => self.line.ask("FLUSH", &[("RTP-Info", place)], &[]).map(|_| ()),
            None => Ok(()),
        }
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.shared.over.store(true, Relaxed);
        let _ = self.line.read.get_ref().set_read_timeout(Some(Duration::from_millis(700)));
        let _ = self.line.ask("TEARDOWN", &[], &[]);
    }
}

pub struct Remote {
    device: Device,
    session: Option<Session>,
    song: Option<Song>,
    /// Where it was paused.
    held: Option<u64>,
    volume: f32,
    spoke: Instant,
}
impl Remote {
    pub fn new(device: Device) -> Result<Self, Trouble> {
        let session = Session::open(device.at)?;
        let mut me = Self { device, session: Some(session), song: None, held: None, volume: 0.3, spoke: Instant::now() };
        // Not all of them say how loud they are, and those get something quiet.
        let line = me.session.as_mut().map(|s| s.line.ask("GET_PARAMETER", &[("Content-Type", "text/parameters".into())], b"volume\r\n"));
        match line {
            Some(Ok(a)) => {
                let text = String::from_utf8_lossy(&a.body).into_owned();
                let level = text.split_once("volume:").and_then(|(_, v)| v.trim().split(['\r', '\n']).next()?.trim().parse::<f32>().ok());
                me.volume = level.map_or(0.3, |db| if db <= -30. { 0. } else { (1. + db.min(0.) / 30.).clamp(0., 1.) })
            }
            Some(Err(Trouble::Gone)) => return Err(Trouble::Gone),
            _ => {}
        }
        me.set_volume(me.volume)?;
        Ok(me)
    }
    fn session(&mut self) -> Result<&mut Session, Trouble> {
        if self.session.is_none() {
            self.session = Some(Session::open(self.device.at)?);
            let volume = self.volume;
            self.set_volume(volume)?
        }
        self.session.as_mut().ok_or(Trouble::Gone)
    }
    /// Plays the song from here on.
    fn begin(&mut self, at: u64) -> Result<(), Trouble> {
        let Some(song) = self.song.clone() else { return Err(Trouble::Refused) };
        let mut pcm = Pcm::open(&song.path, Some(RATE)).map_err(|_| Trouble::Refused)?;
        pcm.seek(at * RATE as u64 / 1000);
        let length = if pcm.duration_ms() > 0 { pcm.duration_ms() } else { song.duration_ms };
        let shows = self.device.shows;
        self.held = None;
        let session = self.session()?;
        // The one before is through, and only its last moments are still on their way. This one comes right behind.
        let follows = session.tape(|t| t.run.is_some() && t.end.is_some()).unwrap_or(false);
        if !follows {
            session.flush()?
        }
        let place = session.tape(|t| {
            (t.song, t.end, t.from) = (Some(pcm), None, (t.n, at));
            if !follows {
                (t.run, t.fresh) = (Some((Instant::now(), t.n)), true)
            }
            t.stamp(t.n)
        });
        let Some(place) = place else { return Err(Trouble::Gone) };
        // What it shows of the song. The music goes on without that too.
        let mut told = Vec::new();
        if shows[0] {
            told.push(session.set("application/x-dmap-tagged", Some(place), &names(&song)))
        }
        if let Some(cover) = shows[1].then(|| rustify_core::local_files::embedded_cover(&song.path)).flatten().filter(|c| c.len() < 1_500_000) {
            let kind = if cover.starts_with(b"\x89PNG") { "image/png" } else { "image/jpeg" };
            told.push(session.set(kind, Some(place), &cover))
        }
        if shows[2] {
            let start = place.wrapping_sub((at * RATE as u64 / 1000) as u32);
            let end = start.wrapping_add((length * RATE as u64 / 1000) as u32);
            told.push(session.set("text/parameters", None, format!("progress: {start}/{place}/{end}\r\n").as_bytes()))
        }
        self.spoke = Instant::now();
        if told.contains(&Err(Trouble::Gone)) { Err(Trouble::Gone) } else { Ok(()) }
    }
}
/// The names of a song as iTunes writes them.
fn names(song: &Song) -> Vec<u8> {
    let tag = |name: &[u8], value: &[u8]| [name, &(value.len() as u32).to_be_bytes(), value].concat();
    let all = [tag(b"minm", song.title.as_bytes()), tag(b"asar", song.artist.as_bytes()), tag(b"asal", song.album.as_bytes())].concat();
    tag(b"mlit", &all)
}
impl Speaker for Remote {
    fn load(&mut self, song: &Song, at: u64) -> Result<(), Trouble> {
        self.song = Some(song.clone());
        self.begin(at)
    }
    fn play(&mut self) -> Result<(), Trouble> {
        match self.held {
            Some(at) => self.begin(at),
            None => Ok(()),
        }
    }
    fn pause(&mut self) -> Result<(), Trouble> {
        let session = self.session()?;
        let at = session.tape(|t| t.heard(Instant::now())).flatten().unwrap_or(0).max(0) as u64;
        session.flush()?;
        self.held = Some(at);
        Ok(())
    }
    fn seek(&mut self, ms: u64) -> Result<(), Trouble> {
        // The rest of what it has is not waited for.
        self.session()?.tape(|t| t.end = None);
        self.begin(ms)
    }
    fn stop(&mut self) {
        (self.song, self.held) = (None, None);
        if let Some(session) = &mut self.session {
            let _ = session.flush();
        }
    }
    fn volume(&mut self) -> Option<f32> {
        Some(self.volume)
    }
    fn set_volume(&mut self, volume: f32) -> Result<(), Trouble> {
        self.volume = volume.clamp(0., 1.);
        let db = if self.volume > 0. { self.volume * 30. - 30. } else { -144. };
        let Some(session) = &mut self.session else { return Ok(()) };
        self.spoke = Instant::now();
        session.set("text/parameters", None, format!("volume: {db:.6}\r\n").as_bytes())
    }
    fn look(&mut self) -> Result<Look, Trouble> {
        let nothing = |state| Look { state, at: None, ours: true };
        let Some(session) = &mut self.session else { return Ok(nothing(State::Idle)) };
        if session.line.is_cut() {
            // Somebody else has it now. It is asked for again with the next song.
            self.session = None;
            self.song = None;
            return Ok(Look { ours: false, ..nothing(State::Idle) });
        }
        if self.spoke.elapsed() > Duration::from_secs(20) {
            self.spoke = Instant::now();
            session.line.ask("OPTIONS", &[], &[])?;
        }
        if let Some(at) = self.held {
            return Ok(Look { at: Some((at, at)), ..nothing(State::Paused) });
        }
        let now = Instant::now();
        let place = session.tape(|t| (t.heard(now), t.end.is_some())).unwrap_or((None, true));
        Ok(match place {
            _ if self.song.is_none() => nothing(State::Idle),
            // The next song has to be on its way before this one is over.
            (_, true) | (None, _) => nothing(State::Idle),
            (Some(at), _) if at < 0 || session.shared.asked.load(Relaxed) == 0 => nothing(State::Loading),
            (Some(at), _) => Look { at: Some((at as u64, at as u64 + 20)), ..nothing(State::Playing) },
        })
    }
    fn fetches(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.shared.asked.load(Relaxed) > 0)
    }
}
/// Where nothing is searched for: macOS plays on them by itself, on every kind of them.
pub const OF_THE_SYSTEM: bool = cfg!(target_os = "macos");
/// Opens the settings in which they are chosen there.
pub fn open_settings() {
    #[cfg(target_os = "macos")]
    if let Ok(mut child) = std::process::Command::new("open").arg("x-apple.systempreferences:com.apple.preference.sound").spawn() {
        std::thread::spawn(move || child.wait());
    }
}
/// Reads back what [`frame`] packed.
#[cfg(test)]
pub fn unpack(bytes: &[u8]) -> Option<Vec<i16>> {
    let bit = |n: usize| bytes[n / 8] >> (7 - n % 8) & 1;
    let bits = |from: usize, n: usize| (from..from + n).fold(0u32, |v, i| v << 1 | bit(i) as u32);
    // Two channels, all of the frames, and not packed.
    if bytes.len() < 1412 || bits(0, 3) != 1 || bits(3, 19) != 0 || bits(22, 1) != 1 || bits(23 + PACKET * 32, 3) != 7 {
        return None;
    }
    Some((0..PACKET * 2).map(|n| bits(23 + n * 16, 16) as u16 as i16).collect())
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_speakers_that_take_open_sound_are_offered() {
        let at: SocketAddr = "192.168.1.9:5000".parse().unwrap();
        let txt = |s: &str| s.split(' ').filter_map(|p| p.split_once('=')).map(|(k, v)| (k.to_owned(), v.to_owned())).collect::<Vec<_>>();
        let one = found("0123456789AB@Kitchen no. 2", at, &txt("cn=0,1 et=0,1 md=0,2 tp=UDP pw=false")).unwrap();
        assert_eq!((one.name.as_str(), one.id.as_str()), ("Kitchen no. 2", "airplay:0123456789AB"));
        assert_eq!(one.how, How::AirPlay(Device { at, shows: [true, false, true] }));
        assert!(found("1@Old", at, &[]).is_some());
        for no in ["et=3,5", "et=0,1 pw=true", "cn=2,3", "tp=TCP"] {
            assert!(found("1@x", at, &txt(no)).is_none(), "{no}")
        }
    }

    #[test]
    fn sound_is_packed_bit_by_bit() {
        let sound: Vec<i16> = (0..PACKET as i32 * 2).map(|n| (n * 91 - 32_000) as i16).collect();
        let packed = frame(&sound);
        // 23 bits before, 3 behind.
        assert_eq!(packed.len(), (23 + PACKET * 32 + 3).div_ceil(8));
        assert_eq!(packed[..3], [0x20, 0, 2 | (sound[0] as u16 >> 15) as u8]);
        assert_eq!(unpack(&packed).unwrap(), sound)
    }

    #[test]
    fn the_tape_knows_what_is_heard() {
        let mut t = Tape::new(0x1234_ffff_ff00);
        let now = Instant::now();
        assert_eq!(t.heard(now), None);
        (t.run, t.from) = (Some((now, 0)), (0, 5000));
        assert_eq!(t.heard(now), Some(3000), "two seconds are on their way");
        assert_eq!(t.heard(now + Duration::from_secs(3)), Some(6000));
        let sync = t.sync(44_100);
        assert_eq!((sync.len(), &sync[..4]), (20, &[0x90, 0xd4, 0, 7][..]));
        assert_eq!(u32::from_be_bytes(sync[16..20].try_into().unwrap()).wrapping_sub(u32::from_be_bytes(sync[4..8].try_into().unwrap())), AHEAD as u32);
        let (one, two) = (t.packet(), t.packet());
        assert_eq!((one[1], two[1]), (0xe0, 0x60));
        assert_eq!(u16::from_be_bytes([two[2], two[3]]), u16::from_be_bytes([one[2], one[3]]).wrapping_add(1));
        let stamp = |p: &[u8]| u32::from_be_bytes(p[4..8].try_into().unwrap());
        assert_eq!(stamp(&two), stamp(&one).wrapping_add(352), "it goes on after the highest number too")
    }
}
