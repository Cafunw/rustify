//! Hands the one file that is played to the speaker that plays it. Its address cannot be guessed, only devices of the
//! home may ask, and there is nothing else to get. It is gone when the speaker is let go.
use super::Song;
use rustify_player::Pcm;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Form {
    /// As it is on the disk.
    File,
    /// Decoded, with a header.
    Wav,
    /// Decoded, without one and the high byte first, as every such device has to know it.
    Raw,
}
struct Offer {
    name: String,
    path: PathBuf,
    form: Form,
    mime: String,
    size: Option<u64>,
    cover: Option<Vec<u8>>,
}
#[derive(Default)]
struct Shared {
    offer: Mutex<Option<Arc<Offer>>>,
    /// The connections that are open, to be closed with everything else.
    open: Mutex<Vec<(u64, TcpStream)>>,
    asked: AtomicU64,
    over: AtomicBool,
}
pub struct Server {
    at: SocketAddr,
    shared: Arc<Shared>,
}
pub struct Shown {
    pub url: String,
    pub info: String,
    pub size: Option<u64>,
    pub cover: Option<String>,
}
/// Requests at a time. A television asks for a few parts of a file at once.
const MOST: usize = 12;
const HEADER: u64 = 44;
/// It can be asked for any place in the file, and played while it still arrives.
const FEATURES: &str = "DLNA.ORG_OP=01;DLNA.ORG_CI=0;DLNA.ORG_FLAGS=01700000000000000000000000000000";

fn info(mime: &str) -> String {
    let profile = match mime {
        "audio/mpeg" => "DLNA.ORG_PN=MP3;",
        "audio/L16" => "DLNA.ORG_PN=LPCM;",
        _ => "",
    };
    format!("{profile}{FEATURES}")
}
/// Whether this is an address of a home.
fn near(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.to_ipv4_mapped().is_some_and(|ip| near(ip.into())),
    }
}

impl Server {
    pub fn start(here: IpAddr) -> std::io::Result<Self> {
        let listener = TcpListener::bind((here, 0))?;
        let at = listener.local_addr()?;
        let shared: Arc<Shared> = Default::default();
        let mine = shared.clone();
        std::thread::spawn(move || {
            let mut n = 0;
            for guest in listener.incoming() {
                if mine.over.load(Relaxed) {
                    break;
                }
                let Ok(guest) = guest else {
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                };
                n += 1;
                let known = guest.peer_addr().is_ok_and(|a| near(a.ip()));
                let (Ok(copy), Ok(mut open)) = (guest.try_clone(), mine.open.lock()) else { continue };
                if !known || open.len() >= MOST {
                    continue;
                }
                open.push((n, copy));
                drop(open);
                let shared = mine.clone();
                std::thread::spawn(move || {
                    let _ = answer(guest, &shared);
                    if let Ok(mut open) = shared.open.lock() {
                        open.retain(|(id, _)| *id != n)
                    }
                });
            }
        });
        Ok(Self { at, shared })
    }
    /// From now on only this can be fetched.
    pub fn offer(&self, song: &Song, form: Form, mime: &str) -> Option<Shown> {
        let mut mime = mime.to_owned();
        let size = match form {
            Form::File => Some(std::fs::metadata(&song.path).ok().filter(|m| m.is_file())?.len()),
            _ => {
                let pcm = Pcm::open(&song.path, None).ok()?;
                if form == Form::Raw {
                    mime = format!("audio/L16;rate={};channels=2", pcm.rate())
                }
                let ms = if pcm.duration_ms() > 0 { pcm.duration_ms() } else { song.duration_ms };
                let sound = ms * pcm.rate() as u64 / 1000 * 4;
                (sound > 0).then_some(sound + if form == Form::Wav { HEADER } else { 0 })
            }
        };
        let name = uuid::Uuid::new_v4().simple().to_string();
        let end = match form {
            Form::File => song.path.extension().and_then(|e| e.to_str()).unwrap_or("mp3").to_lowercase(),
            Form::Wav => "wav".into(),
            Form::Raw => "pcm".into(),
        };
        let cover = rustify_core::local_files::embedded_cover(&song.path);
        let url = |what: &str| format!("http://{}/{name}{what}", self.at);
        let shown = Shown {
            url: url(&format!("/song.{end}")),
            info: format!("http-get:*:{mime}:{}", info(mime.split(';').next().unwrap_or_default())),
            size,
            cover: cover.as_ref().map(|_| url("/cover")),
        };
        let offer = Offer { name, path: song.path.clone(), form, mime, size, cover };
        *self.shared.offer.lock().ok()? = Some(Arc::new(offer));
        Some(shown)
    }
    /// How many times the sound was fetched.
    pub fn asked(&self) -> u64 {
        self.shared.asked.load(Relaxed)
    }
    pub fn is_ours(&self, url: &str) -> bool {
        self.shared.offer.lock().is_ok_and(|o| o.as_ref().is_some_and(|o| url.contains(&o.name)))
    }
    pub fn withdraw(&self) {
        if let Ok(mut offer) = self.shared.offer.lock() {
            *offer = None
        }
        if let Ok(open) = self.shared.open.lock() {
            for (_, guest) in open.iter() {
                let _ = guest.shutdown(std::net::Shutdown::Both);
            }
        }
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.shared.over.store(true, Relaxed);
        self.withdraw();
        // It waits for a guest, and this is the last one.
        let _ = TcpStream::connect_timeout(&self.at, Duration::from_millis(300));
    }
}

/// The part that is asked for: from where, and up to where if that is said.
fn range(line: &str, size: u64) -> Option<(u64, u64)> {
    let (from, to) = line.trim().strip_prefix("bytes=")?.split(',').next()?.trim().split_once('-')?;
    let last = size.checked_sub(1)?;
    let (from, to) = match (from.trim().parse::<u64>().ok(), to.trim().parse::<u64>().ok()) {
        (Some(from), to) => (from, to.unwrap_or(last).min(last)),
        (None, Some(end)) => (size.saturating_sub(end), last),
        _ => return None,
    };
    (from <= to).then_some((from, to))
}

fn answer(mut guest: TcpStream, shared: &Shared) -> std::io::Result<()> {
    guest.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut head = Vec::new();
    let mut byte = [0; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = guest.read(&mut byte)?;
        if n == 0 || head.len() > 16_000 {
            return Ok(());
        }
        head.extend(&byte[..n])
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let mut lines = head.lines();
    let mut first = lines.next().unwrap_or_default().split(' ');
    let (method, path) = (first.next().unwrap_or_default(), first.next().unwrap_or_default());
    let value = |name: &str| head.lines().skip(1).filter_map(|l| l.split_once(':')).find(|(k, _)| k.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim());
    let no = |guest: &mut TcpStream, what: &str| write!(guest, "HTTP/1.1 {what}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    let offer = shared.offer.lock().ok().and_then(|o| o.clone());
    // Some put the whole address there.
    let path = path.split_once("://").and_then(|(_, p)| p.find('/').map(|at| &p[at..])).unwrap_or(path);
    let Some((offer, what)) = offer.and_then(|o| Some((o.clone(), path.strip_prefix('/')?.strip_prefix(o.name.as_str())?.to_owned()))) else {
        return no(&mut guest, "404 Not Found");
    };
    if method != "GET" && method != "HEAD" {
        return no(&mut guest, "405 Method Not Allowed");
    }
    if what == "/cover" {
        let Some(cover) = &offer.cover else { return no(&mut guest, "404 Not Found") };
        let mime = if cover.starts_with(b"\x89PNG") { "image/png" } else { "image/jpeg" };
        write!(guest, "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", cover.len())?;
        return if method == "GET" { guest.write_all(cover) } else { Ok(()) };
    }
    if !what.starts_with("/song.") {
        return no(&mut guest, "404 Not Found");
    }
    let part = match (value("range"), offer.size) {
        (Some(r), Some(size)) => match range(r, size) {
            Some(part) => Some(part),
            None => {
                return write!(guest, "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{size}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
        },
        _ => None,
    };
    let mut out = String::from(if part.is_some() { "HTTP/1.1 206 Partial Content\r\n" } else { "HTTP/1.1 200 OK\r\n" });
    out.push_str(&format!("Content-Type: {}\r\n", offer.mime));
    if let Some(size) = offer.size {
        let (from, to) = part.unwrap_or((0, size.saturating_sub(1)));
        out.push_str(&format!("Accept-Ranges: bytes\r\nContent-Length: {}\r\n", if size == 0 { 0 } else { to - from + 1 }));
        if part.is_some() {
            out.push_str(&format!("Content-Range: bytes {from}-{to}/{size}\r\n"))
        }
    }
    let features = info(offer.mime.split(';').next().unwrap_or_default());
    out.push_str(&format!("transferMode.dlna.org: Streaming\r\ncontentFeatures.dlna.org: {features}\r\nServer: Rustify UPnP/1.1\r\nConnection: close\r\n\r\n"));
    guest.write_all(out.as_bytes())?;
    if method == "HEAD" {
        return Ok(());
    }
    shared.asked.fetch_add(1, Relaxed);
    let from = part.map_or(0, |p| p.0);
    let left = offer.size.map(|size| part.map_or(size, |(from, to)| to - from + 1));
    match offer.form {
        Form::File => {
            let mut file = File::open(&offer.path)?;
            file.seek(SeekFrom::Start(from))?;
            std::io::copy(&mut file.take(left.unwrap_or(u64::MAX)), &mut guest)?;
            Ok(())
        }
        form => plain(&mut guest, &offer, form, from, left),
    }
}
/// The header of a file with `sound` bytes in it.
fn header(rate: u32, sound: u32) -> Vec<u8> {
    let mut out = [b"RIFF".as_slice(), &sound.saturating_add(36).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &1u16.to_le_bytes(), &2u16.to_le_bytes()].concat();
    out.extend([rate, rate * 4].map(u32::to_le_bytes).concat());
    out.extend([4u16, 16].map(u16::to_le_bytes).concat());
    out.extend([b"data".as_slice(), &sound.to_le_bytes()].concat());
    out
}
/// Decodes while it sends, from the byte `from` on. A file that is shorter than it says ends in silence, as the size was promised.
fn plain(guest: &mut TcpStream, offer: &Offer, form: Form, from: u64, left: Option<u64>) -> std::io::Result<()> {
    let mut pcm = Pcm::open(&offer.path, None).map_err(std::io::Error::other)?;
    let head = if form == Form::Wav { header(pcm.rate(), offer.size.map_or(u32::MAX - 36, |s| (s - HEADER).min(u32::MAX as u64 - 36) as u32)) } else { Vec::new() };
    let mut left = left.unwrap_or(u64::MAX);
    if let Some(rest) = head.get(from as usize..).filter(|r| !r.is_empty()) {
        let n = rest.len().min(left as usize);
        guest.write_all(&rest[..n])?;
        left -= n as u64
    }
    let at = from.saturating_sub(head.len() as u64);
    if at >= 4 {
        pcm.seek(at / 4)
    }
    let mut skip = (at % 4) as usize;
    let mut sound = vec![0i16; 4096 * 2];
    let mut bytes = Vec::with_capacity(sound.len() * 2);
    while left > 0 {
        let frames = pcm.read(&mut sound);
        if frames == 0 && offer.size.is_none() {
            break;
        }
        let used = if frames == 0 { &mut sound[..] } else { &mut sound[..frames * 2] };
        if frames == 0 {
            used.fill(0)
        }
        bytes.clear();
        bytes.extend(used.iter().flat_map(|s| if form == Form::Raw { s.to_be_bytes() } else { s.to_le_bytes() }));
        let part = &bytes[std::mem::take(&mut skip).min(bytes.len())..];
        let n = (part.len() as u64).min(left) as usize;
        guest.write_all(&part[..n])?;
        left -= n as u64
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(url: &str, more: &str) -> (String, Vec<u8>) {
        let (host, path) = url.strip_prefix("http://").unwrap().split_once('/').unwrap();
        let mut s = TcpStream::connect(host).unwrap();
        write!(s, "GET /{path} HTTP/1.1\r\nHost: {host}\r\n{more}\r\n").unwrap();
        let mut all = Vec::new();
        s.read_to_end(&mut all).unwrap();
        let end = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        (String::from_utf8(all[..end].to_vec()).unwrap(), all[end..].to_vec())
    }

    #[test]
    fn a_part_is_what_was_asked_for() {
        assert_eq!(range("bytes=0-", 100), Some((0, 99)));
        assert_eq!(range("bytes=10-19", 100), Some((10, 19)));
        assert_eq!(range("bytes=90-500", 100), Some((90, 99)));
        assert_eq!(range("bytes=-10", 100), Some((90, 99)));
        assert_eq!((range("bytes=100-", 100), range("bytes=5-2", 100), range("lines=1-2", 100), range("bytes=0-", 0)), (None, None, None, None))
    }

    #[test]
    fn only_the_song_that_plays_can_be_fetched() {
        let path = std::env::temp_dir().join(format!("rustify-serve-{}.wav", std::process::id()));
        let sound: Vec<i16> = (0..20_000).collect();
        let mut wav = header(44_100, 40_000);
        // One channel.
        wav[22] = 1;
        wav[32] = 2;
        wav[28..32].copy_from_slice(&88_200u32.to_le_bytes());
        wav.extend(sound.iter().flat_map(|s| s.to_le_bytes()));
        std::fs::write(&path, &wav).unwrap();
        let song = Song { path: path.clone(), title: "a".into(), duration_ms: 453, ..Default::default() };
        let server = Server::start(std::net::Ipv4Addr::LOCALHOST.into()).unwrap();
        let shown = server.offer(&song, Form::File, "audio/wav").unwrap();
        let (head, body) = ask(&shown.url, "");
        assert!(head.starts_with("HTTP/1.1 200") && body == wav, "{head}");
        let (head, body) = ask(&shown.url, "Range: bytes=100-199\r\n");
        assert!(head.starts_with("HTTP/1.1 206") && head.contains(&format!("Content-Range: bytes 100-199/{}", wav.len())) && body == wav[100..200], "{head}");
        assert!(ask(&shown.url, "Range: bytes=900000-\r\n").0.starts_with("HTTP/1.1 416"));
        assert_eq!(server.asked(), 2);
        assert!(server.is_ours(&shown.url) && !server.is_ours("http://192.168.1.2/other.mp3"));
        assert!(ask(&format!("http://{}/etc/passwd", server.at), "").0.starts_with("HTTP/1.1 404"));

        let old = shown.url;
        let shown = server.offer(&song, Form::Wav, "audio/wav").unwrap();
        assert!(ask(&old, "").0.starts_with("HTTP/1.1 404"), "the last song is gone");
        let (_, whole) = ask(&shown.url, "");
        assert_eq!(whole.len() as u64, shown.size.unwrap());
        assert_eq!(whole[..44], header(44_100, whole.len() as u32 - 44)[..]);
        let at = |n: usize| i16::from_le_bytes([whole[44 + n * 4], whole[45 + n * 4]]);
        assert!((at(5000) - 5000).abs() <= 1 && (at(12_000) - 12_000).abs() <= 1);
        // A part from the middle is the same as in the whole, also from an odd byte on.
        for from in [0, 10, 44, 45, 40_003] {
            let (_, body) = ask(&shown.url, &format!("Range: bytes={from}-{}\r\n", from + 999));
            assert!(body == whole[from..from + 1000], "from {from}");
        }
        let raw = server.offer(&song, Form::Raw, "audio/L16").unwrap();
        assert!(raw.info.contains("audio/L16;rate=44100;channels=2:DLNA.ORG_PN=LPCM"));
        let (_, body) = ask(&raw.url, "");
        assert!((i16::from_be_bytes([body[8000], body[8001]]) - 2000).abs() <= 1);
        server.withdraw();
        assert!(ask(&raw.url, "").0.starts_with("HTTP/1.1 404"));
        let at = server.at;
        drop(server);
        std::thread::sleep(Duration::from_millis(100));
        assert!(TcpStream::connect_timeout(&at, Duration::from_millis(300)).is_err());
        let _ = std::fs::remove_file(path);
    }
}
