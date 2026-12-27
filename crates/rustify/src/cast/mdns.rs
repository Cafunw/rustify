//! What mDNS knows of the speakers with AirPlay in the network.
use super::find::{ask, Way, MOST};
use super::{airplay, Found};
use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

/// One thing that mDNS knows.
#[derive(Clone, Debug, PartialEq)]
enum Data {
    Ptr(String),
    Srv(u16, String),
    Txt(Vec<(String, String)>),
    A(Ipv4Addr),
}
const PTR: u16 = 12;
const TXT: u16 = 16;
const SRV: u16 = 33;
const A: u16 = 1;
const RAOP: &str = "_raop._tcp.local";

fn question(name: &str, kinds: &[u16]) -> Vec<u8> {
    let mut out = vec![0, 0, 0, 0, 0, kinds.len() as u8, 0, 0, 0, 0, 0, 0];
    // The first label is the name of a speaker, which may have dots in it.
    let labels: Vec<&str> = match name.strip_suffix(RAOP).and_then(|l| l.strip_suffix('.')) {
        Some(first) => std::iter::once(first).chain(RAOP.split('.')).collect(),
        None => name.split('.').collect(),
    };
    for kind in kinds {
        for l in &labels {
            let l = &l.as_bytes()[..l.len().min(63)];
            out.push(l.len() as u8);
            out.extend(l)
        }
        out.push(0);
        out.extend(kind.to_be_bytes());
        // The answer may come to us alone.
        out.extend([0x80, 1])
    }
    out
}
/// The name at `at`, and where it ends.
fn name_at(b: &[u8], mut at: usize) -> Option<(String, usize)> {
    let mut name = String::new();
    let mut end = None;
    for _ in 0..64 {
        let n = *b.get(at)? as usize;
        match n >> 6 {
            0 if n == 0 => return Some((name, end.unwrap_or(at + 1))),
            0 => {
                if !name.is_empty() {
                    name.push('.')
                }
                name.push_str(&String::from_utf8_lossy(b.get(at + 1..at + 1 + n)?));
                at += 1 + n
            }
            3 => {
                end = end.or(Some(at + 2));
                at = (n & 63) << 8 | *b.get(at + 1)? as usize
            }
            _ => return None,
        }
    }
    None
}
fn records(b: &[u8]) -> Option<Vec<(String, Data)>> {
    let two = |at: usize| Some(u16::from_be_bytes([*b.get(at)?, *b.get(at + 1)?]));
    if two(2)? & 0x8000 == 0 {
        return None;
    }
    let mut at = 12;
    for _ in 0..two(4)? {
        at = name_at(b, at)?.1 + 4
    }
    let mut out = Vec::new();
    for _ in 0..(two(6)? as usize + two(8)? as usize + two(10)? as usize).min(200) {
        let Some((name, next)) = name_at(b, at) else { break };
        let (Some(kind), Some(len)) = (two(next), two(next + 8)) else { break };
        let from = next + 10;
        let Some(data) = b.get(from..from + len as usize) else { break };
        at = from + len as usize;
        let data = match kind {
            PTR => name_at(b, from).map(|n| Data::Ptr(n.0)),
            SRV if data.len() > 6 => name_at(b, from + 6).map(|n| Data::Srv(u16::from_be_bytes([data[4], data[5]]), n.0)),
            A if data.len() == 4 => Some(Data::A(Ipv4Addr::new(data[0], data[1], data[2], data[3]))),
            TXT => Some(Data::Txt(texts(data))),
            _ => None,
        };
        out.extend(data.map(|d| (name, d)))
    }
    Some(out)
}
fn texts(mut data: &[u8]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    while let Some((n, rest)) = data.split_first() {
        let n = (*n as usize).min(rest.len());
        let line = String::from_utf8_lossy(&rest[..n]).into_owned();
        let (k, v) = line.split_once('=').unwrap_or((&line, ""));
        out.push((k.to_lowercase(), v.to_owned()));
        data = &rest[n..]
    }
    out
}

pub fn search(way: &Way, add: &(impl Fn(Found) + Sync)) {
    #[derive(Default)]
    struct Half {
        port: Option<(u16, String)>,
        txt: Option<Vec<(String, String)>>,
        who: Option<IpAddr>,
        asked: bool,
        done: bool,
    }
    let mut halves: BTreeMap<String, Half> = BTreeMap::new();
    let mut hosts: BTreeMap<String, Ipv4Addr> = BTreeMap::new();
    ask(way.from, way.to, &[question(RAOP, &[PTR])], |socket, bytes, who| {
        for (name, data) in records(bytes).unwrap_or_default() {
            let speaker = |n: &str| n.to_lowercase().ends_with(&format!(".{RAOP}"));
            match data {
                Data::Ptr(to) if name.eq_ignore_ascii_case(RAOP) && speaker(&to) && halves.len() < MOST => {
                    halves.entry(to).or_default().who.get_or_insert(who.ip());
                }
                Data::Srv(port, host) if speaker(&name) && halves.len() < MOST => halves.entry(name).or_default().port = Some((port, host)),
                Data::Txt(txt) if speaker(&name) && halves.len() < MOST => halves.entry(name).or_default().txt = Some(txt),
                Data::A(ip) if hosts.len() < MOST => {
                    hosts.insert(name.to_lowercase(), ip);
                }
                _ => {}
            }
        }
        for (name, half) in halves.iter_mut().filter(|(_, h)| !h.done) {
            if let (Some((port, host)), Some(txt)) = (&half.port, &half.txt) {
                // Who answered is good enough if the name of its computer was left out.
                let ip = hosts.get(&host.to_lowercase()).copied().map(IpAddr::V4).or(half.who);
                if let Some(ip) = ip {
                    half.done = true;
                    let name = &name[..name.len() - RAOP.len() - 1];
                    if let Some(found) = airplay::found(name, SocketAddr::new(ip, *port), txt) {
                        add(found)
                    }
                }
            } else if !std::mem::replace(&mut half.asked, true) {
                let _ = socket.send_to(&question(name, &[SRV, TXT]), way.to);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_mdns_answers_is_read_with_its_shortcuts() {
        let name = "0123456789AB@Kitchen no. 2";
        let mut b = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 3];
        let label = |b: &mut Vec<u8>, l: &str| {
            b.push(l.len() as u8);
            b.extend(l.as_bytes())
        };
        let head = |b: &mut Vec<u8>, kind: u16, len: usize| {
            b.extend(kind.to_be_bytes());
            b.extend([0x80, 1, 0, 0, 0, 120]);
            b.extend((len as u16).to_be_bytes())
        };
        // _raop._tcp.local at 12
        label(&mut b, "_raop");
        label(&mut b, "_tcp");
        label(&mut b, "local");
        b.push(0);
        head(&mut b, PTR, name.len() + 3);
        let speaker = b.len() as u8;
        label(&mut b, name);
        b.extend([0xc0, 12]);
        b.extend([0xc0, speaker]);
        head(&mut b, SRV, 6 + 2 + 5);
        b.extend([0, 0, 0, 0, 0x13, 0x88]);
        let host = b.len() as u8;
        label(&mut b, "host");
        b.extend([0xc0, 12 + 6 + 5]);
        b.extend([0xc0, speaker]);
        let txt = b"\x08cn=0,1,2\x06et=0,1\x07am=Test\0";
        head(&mut b, TXT, txt.len());
        b.extend(txt);
        b.extend([0xc0, host]);
        head(&mut b, A, 4);
        b.extend([192, 168, 1, 9]);
        let all = records(&b).unwrap();
        let full = format!("{name}.{RAOP}");
        assert_eq!(all[0], (RAOP.into(), Data::Ptr(full.clone())));
        assert_eq!(all[1], (full.clone(), Data::Srv(5000, "host.local".into())));
        assert!(matches!(&all[2], (n, Data::Txt(t)) if *n == full && t[1] == ("et".into(), "0,1".into())));
        assert_eq!(all[3], ("host.local".into(), Data::A(Ipv4Addr::new(192, 168, 1, 9))));
        // Whatever comes in, nothing breaks.
        for n in 0..b.len() {
            records(&b[..n]);
            let mut other = b.clone();
            other[n] ^= 0xff;
            records(&other);
        }
        let asked = question(&full, &[SRV, TXT]);
        assert_eq!(name_at(&asked, 12).unwrap().0, full);
        assert_eq!(asked[12] as usize, name.len(), "a dot in a name does not split it")
    }
}
