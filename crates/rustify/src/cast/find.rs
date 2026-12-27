//! Looks for speakers in the network: those that speak UPnP answer a search on the usual address, and those with
//! AirPlay are known to mDNS. Nothing here listens for longer than a search takes.
use super::{airplay, dlna, mdns, Found, How};
use std::collections::{BTreeMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg_attr(test, allow(dead_code))]
const SSDP: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(239, 255, 255, 250), 1900);
#[cfg_attr(test, allow(dead_code))]
const MDNS: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(224, 0, 0, 251), 5353);
/// How long an answer is waited for, and when it is asked once more: such packets get lost.
const LASTS: Duration = Duration::from_millis(4200);
const AGAIN: Duration = Duration::from_millis(900);
/// More than this in one home is somebody playing tricks.
pub const MOST: usize = 48;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Upnp,
    AirPlay,
}
/// Where a search goes to: from this address of the computer to that one.
#[derive(Clone, Copy, Debug)]
pub struct Way {
    pub from: Ipv4Addr,
    pub to: SocketAddr,
    kind: Kind,
}
/// In tests a search only goes to what they made up themselves.
#[cfg(test)]
pub static ONLY: Mutex<Vec<(Kind, SocketAddr)>> = Mutex::new(Vec::new());

/// Where a packet to `to` leaves this computer. Nothing is sent for it.
pub fn facing(to: SocketAddr) -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect(to).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}
/// The addresses of this computer that a home network can be behind. Virtual machines and a VPN have some too, so
/// one alone is not enough.
fn ways() -> Vec<Way> {
    #[cfg(test)]
    {
        ONLY.lock().unwrap().iter().map(|(kind, to)| Way { from: Ipv4Addr::LOCALHOST, to: *to, kind: *kind }).collect()
    }
    #[cfg(not(test))]
    {
        #[cfg(feature = "lab")]
        if crate::lab::fixture::active() {
            return Vec::new();
        }
        let near = ["239.255.255.250", "192.0.2.1", "192.168.0.1", "192.168.1.1", "192.168.178.1", "10.0.0.1", "172.16.0.1"];
        let mut all: Vec<Ipv4Addr> = near.iter().filter_map(|ip| facing(SocketAddr::new(ip.parse().ok()?, 1900))).collect();
        use std::net::ToSocketAddrs;
        // Windows knows all of its own addresses by the name of the computer.
        if let Some(name) = std::env::var("COMPUTERNAME").ok().filter(|_| cfg!(windows)) {
            all.extend((name.as_str(), 0).to_socket_addrs().into_iter().flatten().filter_map(|a| match a.ip() {
                IpAddr::V4(ip) => Some(ip),
                _ => None,
            }))
        }
        let mut seen = HashSet::new();
        all.retain(|ip| !ip.is_loopback() && !ip.is_link_local() && seen.insert(*ip));
        all.truncate(8);
        let kinds = [(Kind::Upnp, SSDP), (Kind::AirPlay, MDNS)].into_iter().filter(|(k, _)| *k == Kind::Upnp || !airplay::OF_THE_SYSTEM);
        kinds.flat_map(|(kind, to)| all.iter().map(move |from| Way { from: *from, to: to.into(), kind })).collect()
    }
}

/// Searches, and tells of everything that was found so far whenever there is more. Blocks for some seconds.
pub fn search(news: impl Fn(Vec<Found>) + Send + Sync) {
    let all: Mutex<BTreeMap<String, Found>> = Default::default();
    let add = |one: Found| {
        let Ok(mut all) = all.lock() else { return };
        if all.len() < MOST && all.insert(one.id.clone(), one).is_none() {
            news(tidy(all.values()))
        }
    };
    let ways = ways();
    std::thread::scope(|scope| {
        for way in &ways {
            scope.spawn(|| match way.kind {
                Kind::Upnp => ssdp(way, &add),
                Kind::AirPlay => mdns::search(way, &add),
            });
        }
    });
}

/// By name. What answers in both languages is there once: over UPnP the files stay as they are.
fn tidy<'a>(all: impl Iterator<Item = &'a Found> + Clone) -> Vec<Found> {
    let twice = |f: &Found| matches!(f.how, How::AirPlay(_)) && all.clone().any(|o| matches!(o.how, How::Dlna(_)) && o.ip() == f.ip());
    let mut list: Vec<Found> = all.clone().filter(|f| !twice(f)).cloned().collect();
    list.sort_by_key(|f| (f.name.to_lowercase(), f.id.clone()));
    list
}

/// Sends `packets` twice and hands over every answer until the time is over.
pub fn ask(from: Ipv4Addr, to: SocketAddr, packets: &[Vec<u8>], mut answer: impl FnMut(&UdpSocket, &[u8], SocketAddr)) -> Option<()> {
    let socket = UdpSocket::bind((from, 0)).ok()?;
    let _ = socket.set_multicast_ttl_v4(2);
    let _ = socket.set_multicast_loop_v4(true);
    socket.set_read_timeout(Some(Duration::from_millis(150))).ok()?;
    let begun = Instant::now();
    let mut sent = 0;
    let mut buffer = [0; 9000];
    while begun.elapsed() < LASTS {
        if sent == 0 || sent == 1 && begun.elapsed() > AGAIN {
            sent += 1;
            for p in packets {
                let _ = socket.send_to(p, to);
            }
        }
        if let Ok((n, who)) = socket.recv_from(&mut buffer) {
            answer(&socket, &buffer[..n], who)
        } else if cfg!(test) && begun.elapsed() > Duration::from_millis(1200) {
            break;
        }
    }
    Some(())
}

fn ssdp(way: &Way, add: &(impl Fn(Found) + Sync)) {
    let packets: Vec<_> = ["urn:schemas-upnp-org:device:MediaRenderer:1", "urn:schemas-upnp-org:service:AVTransport:1"]
        .map(|what| format!("M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {what}\r\nUSER-AGENT: Rustify UPnP/1.1\r\n\r\n").into_bytes())
        .into();
    let mut seen = HashSet::new();
    std::thread::scope(|scope| {
        ask(way.from, way.to, &packets, |_, bytes, who| {
            let Some(place) = location(bytes, who.ip()) else { return };
            if seen.len() < MOST && seen.insert(place.clone()) {
                scope.spawn(move || {
                    if let Some(found) = dlna::describe(&place) {
                        add(found)
                    }
                });
            }
        });
    });
}
/// Where an answer says that it is described. Only the device itself may say so, and only about itself.
fn location(bytes: &[u8], who: IpAddr) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    let mut lines = text.lines();
    if !lines.next()?.starts_with("HTTP/1.1 200") {
        return None;
    }
    let place = lines.filter_map(|l| l.split_once(':')).find(|(k, _)| k.trim().eq_ignore_ascii_case("location"))?.1.trim().to_owned();
    (dlna::host_of(&place)?.ip() == who).then_some(place)
}

/// Searches on a thread of its own. The receiver hears of what there is until it ends.
pub fn begin(tell: impl Fn(Vec<Found>, bool) + Send + Sync + 'static) {
    std::thread::spawn(move || {
        let last: Arc<Mutex<Vec<Found>>> = Default::default();
        search(|all| {
            if let Ok(mut last) = last.lock() {
                last.clone_from(&all)
            }
            tell(all, false)
        });
        let all = last.lock().map(|l| l.clone()).unwrap_or_default();
        tell(all, true)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_device_itself_says_where_it_is_described() {
        let me: IpAddr = "192.168.1.20".parse().unwrap();
        let answer = b"HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=1800\r\nLocation:  http://192.168.1.20:8080/d.xml\r\nST: x\r\n\r\n";
        assert_eq!(location(answer, me).as_deref(), Some("http://192.168.1.20:8080/d.xml"));
        assert_eq!(location(answer, "192.168.1.21".parse().unwrap()), None);
        assert_eq!(location(b"NOTIFY * HTTP/1.1\r\nLocation: http://192.168.1.20/\r\n\r\n", me), None);
        assert_eq!(location(b"HTTP/1.1 200 OK\r\nLocation: file:///etc/passwd\r\n\r\n", me), None);
        assert_eq!(location(b"\xff\xfe", me), None)
    }

    #[test]
    fn a_speaker_with_two_languages_is_there_once() {
        let of = |name: &str, ip: &str, airplay: bool| {
            let at: SocketAddr = format!("{ip}:80").parse().unwrap();
            let how = if airplay { airplay::found(name, at, &[]).unwrap().how } else { How::Dlna(dlna::Device::nowhere(at)) };
            Found { id: format!("{name}{airplay}"), name: name.into(), about: String::new(), how }
        };
        let all = [of("b", "10.0.0.2", true), of("c", "10.0.0.2", false), of("A", "10.0.0.3", true), of("d", "10.0.0.4", false)];
        let names: Vec<String> = tidy(all.iter()).into_iter().map(|f| f.name).collect();
        assert_eq!(names, ["A", "c", "d"])
    }
}
