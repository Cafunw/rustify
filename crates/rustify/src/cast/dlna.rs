//! Speakers and televisions that speak UPnP, also called DLNA. They are told where a file is, fetch it from this
//! computer and play it by themselves.
use super::serve::{Form, Server};
use super::{Found, How, Look, Song, Speaker, State, Trouble};
use reqwest::blocking::Client;
use reqwest::Url;
use std::io::Read;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::time::Duration;

const TRANSPORT: &str = "urn:schemas-upnp-org:service:AVTransport:1";
const RENDERING: &str = "urn:schemas-upnp-org:service:RenderingControl:1";
const CONNECTION: &str = "urn:schemas-upnp-org:service:ConnectionManager:1";
/// No description or answer is longer than this.
const MOST: u64 = 512 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub at: SocketAddr,
    transport: String,
    rendering: Option<String>,
    /// Where its volume is described.
    range: Option<String>,
    connection: Option<String>,
}

#[cfg(test)]
impl Device {
    pub fn nowhere(at: SocketAddr) -> Self {
        Self { at, transport: String::new(), rendering: None, range: None, connection: None }
    }
}

/// The computer an address is about, if it is one of the home by its number.
pub fn host_of(url: &str) -> Option<SocketAddr> {
    let url = Url::parse(url).ok().filter(|u| u.scheme() == "http")?;
    let ip: IpAddr = url.host_str()?.parse().ok()?;
    Some(SocketAddr::new(ip, url.port_or_known_default()?))
}
fn client() -> Option<Client> {
    // What is in the home is not reached over a proxy, and leads nowhere else. Some devices only know headers with capitals.
    Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(5)).http1_title_case_headers().build().ok()
}
fn get(client: &Client, url: &str) -> Option<String> {
    let answer = client.get(url).send().ok()?.error_for_status().ok()?;
    let mut bytes = Vec::new();
    answer.take(MOST).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// What is inside of every element of this name, whatever stands before its colon.
fn all<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(open) = rest.find('<') {
        rest = &rest[open + 1..];
        let Some(end) = rest.find('>') else { break };
        let tag = &rest[..end];
        let whole = tag.split([' ', '\t', '\r', '\n', '/']).next().unwrap_or_default();
        if whole.rsplit(':').next() != Some(name) || tag.ends_with('/') || whole.is_empty() {
            continue;
        }
        let inner = &rest[end + 1..];
        let close = format!("</{whole}");
        // The name of another element can begin with this one.
        let ends = |at: &usize| inner[at + close.len()..].starts_with(['>', ' ', '\t', '\r', '\n']);
        let Some(to) = inner.match_indices(&close).map(|m| m.0).find(ends) else { break };
        out.push(&inner[..to]);
        rest = &inner[to..]
    }
    out
}
fn one(xml: &str, name: &str) -> Option<String> {
    let inner = all(xml, name).first()?.trim();
    let inner = inner.strip_prefix("<![CDATA[").and_then(|x| x.strip_suffix("]]>")).unwrap_or(inner);
    Some(plain(inner)).filter(|x| !x.is_empty())
}
fn plain(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.find(';').filter(|end| *end < 10);
        let sign = end.and_then(|end| match &rest[1..end] {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            n => {
                let n = n.strip_prefix('#')?;
                char::from_u32(n.strip_prefix('x').map_or_else(|| n.parse().ok(), |x| u32::from_str_radix(x, 16).ok())?)
            }
        });
        out.push(sign.unwrap_or('&'));
        rest = &rest[if sign.is_some() { end.unwrap_or(0) + 1 } else { 1 }..]
    }
    out + rest
}
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // XML has no other signs of this kind, and one of them would spoil the whole message.
            c if c < ' ' && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

/// Reads what a device says about itself. `None` if it plays nothing.
pub fn describe(place: &str) -> Option<Found> {
    let xml = get(&client()?, place)?;
    read(place, &xml)
}
fn read(place: &str, xml: &str) -> Option<Found> {
    let at = host_of(place)?;
    let base = one(xml, "URLBase").and_then(|b| Url::parse(&b).ok()).filter(|b| host_of(b.as_str()).is_some_and(|h| h.ip() == at.ip())).or_else(|| Url::parse(place).ok())?;
    // It may only be controlled where it is.
    let url = |service: &str, what: &str| {
        let url = base.join(&one(service, what)?).ok()?.to_string();
        host_of(&url).filter(|h| h.ip() == at.ip()).map(|_| url)
    };
    let services = all(xml, "service");
    let service = |kind: &str| services.iter().copied().find(|s| one(s, "serviceType").is_some_and(|t| t.rsplit_once(':').map(|t| t.0) == kind.rsplit_once(':').map(|t| t.0)));
    let rendering = service(RENDERING);
    let device = Device {
        at,
        transport: url(service(TRANSPORT)?, "controlURL")?,
        rendering: rendering.and_then(|s| url(s, "controlURL")),
        range: rendering.and_then(|s| url(s, "SCPDURL")),
        connection: service(CONNECTION).and_then(|s| url(s, "controlURL")),
    };
    let model = one(xml, "modelName").unwrap_or_default();
    let maker = one(xml, "manufacturer").unwrap_or_default();
    // Many a model has the name of its maker in it.
    let about = if model.to_lowercase().contains(&maker.to_lowercase()) { model.clone() } else { format!("{maker} {model}").trim().to_owned() };
    let name = one(xml, "friendlyName").unwrap_or_else(|| if about.is_empty() { at.ip().to_string() } else { about.clone() });
    let id = one(xml, "UDN").unwrap_or_else(|| device.transport.clone());
    let short = |s: String| s.chars().filter(|c| !c.is_control()).take(80).collect::<String>();
    Some(Found { id: short(id), name: short(name), about: short(about), how: How::Dlna(device) })
}

/// What other names a format goes by. The first is the usual one.
fn mimes(ext: &str) -> &'static [&'static str] {
    match ext {
        "mp3" => &["audio/mpeg", "audio/mp3", "audio/x-mp3", "audio/mpeg3"],
        "flac" => &["audio/flac", "audio/x-flac"],
        "ogg" | "oga" => &["audio/ogg", "application/ogg", "audio/x-ogg"],
        "wav" => &["audio/wav", "audio/x-wav", "audio/wave"],
        "m4a" => &["audio/mp4", "audio/m4a", "audio/x-m4a", "audio/aac"],
        "aac" => &["audio/aac", "audio/x-aac", "audio/vnd.dlna.adts", "audio/aacp"],
        _ => &["application/octet-stream"],
    }
}
/// In which form a file goes to a device that says it takes `sink`.
fn form(path: &Path, sink: &str) -> (Form, String) {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_lowercase();
    let own = mimes(&ext);
    let takes: Vec<&str> = sink.split(',').filter_map(|p| p.trim().strip_prefix("http-get:*:")).map(|p| p.split([':', ';']).next().unwrap_or_default()).collect();
    let known = |list: &[&str]| list.iter().find(|m| takes.iter().any(|t| t.eq_ignore_ascii_case(m))).map(|m| m.to_string());
    if let Some(mime) = known(own) {
        return (Form::File, mime);
    }
    // One that says nothing may take it all the same.
    if takes.is_empty() || takes.contains(&"*") || takes.contains(&"audio/*") {
        return (Form::File, own[0].into());
    }
    match known(mimes("wav")) {
        Some(mime) => (Form::Wav, mime),
        None if takes.iter().any(|t| t.eq_ignore_ascii_case("audio/L16")) => (Form::Raw, "audio/L16".into()),
        None => (Form::File, own[0].into()),
    }
}

fn clock(ms: u64) -> String {
    format!("{}:{:02}:{:02}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60)
}
/// From when to when a place is that a device tells, in ms: most of them only count whole seconds.
fn span(text: &str) -> Option<(u64, u64)> {
    let (whole, part) = text.trim().split_once('.').unwrap_or((text.trim(), ""));
    let mut secs = 0;
    let mut parts = 0;
    for p in whole.split(':') {
        secs = secs * 60 + p.parse::<u64>().ok().filter(|p| *p < 100_000)?;
        parts += 1
    }
    if parts != 3 {
        return None;
    }
    let part = part.split('/').next().unwrap_or_default();
    let fine: Option<u64> = (!part.is_empty()).then(|| format!("{part:0<3}").chars().take(3).collect::<String>().parse().ok()).flatten();
    // Those that write zeros there do not know it better.
    Some(match fine.filter(|f| *f > 0) {
        Some(f) => (secs * 1000 + f, secs * 1000 + f + 50),
        None => (secs * 1000, secs * 1000 + 999),
    })
}

/// A device that is played on.
pub struct Remote {
    device: Device,
    client: Client,
    server: Server,
    /// What it says that it can play.
    sink: String,
    /// What it counts its volume up to.
    loudest: u32,
    song: Option<(Song, Form)>,
    /// The song begins here as soon as it plays.
    from: Option<u64>,
    fetched: u64,
}
impl Remote {
    /// Asks whether it is there and what it can do.
    pub fn new(device: Device) -> Result<Self, Trouble> {
        let client = client().ok_or(Trouble::Gone)?;
        let here = super::find::facing(device.at).ok_or(Trouble::Gone)?;
        let server = Server::start(here.into()).map_err(|_| Trouble::Blocked)?;
        let mut me = Self { device, client, server, sink: String::new(), loudest: 100, song: None, from: None, fetched: 0 };
        me.look()?;
        if let Some(url) = me.device.connection.clone() {
            me.sink = me.ask(&url, CONNECTION, "GetProtocolInfo", "").ok().and_then(|x| one(&x, "Sink")).unwrap_or_default()
        }
        if let Some(xml) = me.device.range.as_ref().and_then(|url| get(&me.client, url)) {
            let volume = all(&xml, "stateVariable").into_iter().find(|v| one(v, "name").as_deref() == Some("Volume"));
            me.loudest = volume.and_then(|v| one(v, "maximum")?.parse().ok()).filter(|n| (1..=10_000).contains(n)).unwrap_or(100)
        }
        Ok(me)
    }
    fn ask(&self, url: &str, service: &str, action: &str, values: &str) -> Result<String, Trouble> {
        let values = if service == CONNECTION { String::new() } else { format!("<InstanceID>0</InstanceID>{values}") };
        let body = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:{action} xmlns:u=\"{service}\">{values}</u:{action}></s:Body></s:Envelope>"
        );
        let sent = self.client.post(url).header("Content-Type", "text/xml; charset=\"utf-8\"").header("SOAPAction", format!("\"{service}#{action}\"")).body(body).send();
        let answer = sent.map_err(|_| Trouble::Gone)?;
        let fine = answer.status().is_success();
        let mut bytes = Vec::new();
        answer.take(MOST).read_to_end(&mut bytes).map_err(|_| Trouble::Gone)?;
        if fine { Ok(String::from_utf8_lossy(&bytes).into_owned()) } else { Err(Trouble::Refused) }
    }
    fn transport(&self, action: &str, values: &str) -> Result<String, Trouble> {
        self.ask(&self.device.transport, TRANSPORT, action, values)
    }
    fn begin(&mut self, song: &Song, form: Form, mime: &str) -> Result<(), Trouble> {
        self.fetched = self.server.asked();
        let shown = self.server.offer(song, form, mime).ok_or(Trouble::Refused)?;
        let meta = didl(song, &shown.url, &shown.info, shown.size, shown.cover.as_deref());
        let values = format!("<CurrentURI>{}</CurrentURI><CurrentURIMetaData>{}</CurrentURIMetaData>", escaped(&shown.url), escaped(&meta));
        self.transport("SetAVTransportURI", &values)?;
        self.transport("Play", "<Speed>1</Speed>").map(|_| ())
    }
}
fn didl(song: &Song, url: &str, info: &str, size: Option<u64>, cover: Option<&str>) -> String {
    let mut out = String::from("<DIDL-Lite xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\"><item id=\"1\" parentID=\"0\" restricted=\"1\">");
    let mut add = |name: &str, value: &str| {
        if !value.is_empty() {
            out.push_str(&format!("<{name}>{}</{name}>", escaped(value)))
        }
    };
    add("dc:title", &song.title);
    add("dc:creator", &song.artist);
    add("upnp:artist", &song.artist);
    add("upnp:album", &song.album);
    add("upnp:albumArtURI", cover.unwrap_or_default());
    add("upnp:class", "object.item.audioItem.musicTrack");
    let size = size.map(|n| format!(" size=\"{n}\"")).unwrap_or_default();
    let length = if song.duration_ms > 0 { format!(" duration=\"{}.{:03}\"", clock(song.duration_ms), song.duration_ms % 1000) } else { String::new() };
    out.push_str(&format!("<res protocolInfo=\"{}\"{size}{length}>{}</res></item></DIDL-Lite>", escaped(info), escaped(url)));
    out
}

impl Speaker for Remote {
    fn load(&mut self, song: &Song, at: u64) -> Result<(), Trouble> {
        // Some only take another song when the last one is over.
        if self.song.is_some() {
            let _ = self.transport("Stop", "");
        }
        let (form, mime) = form(&song.path, &self.sink);
        self.from = (at >= 1000).then_some(at);
        self.song = Some((song.clone(), form));
        match self.begin(song, form, &mime) {
            // It said that it knows the format, and does not after all.
            Err(Trouble::Refused) if form == Form::File => {
                self.song = Some((song.clone(), Form::Wav));
                let _ = self.transport("Stop", "");
                self.begin(song, Form::Wav, "audio/wav")
            }
            done => done,
        }
    }
    fn play(&mut self) -> Result<(), Trouble> {
        self.transport("Play", "<Speed>1</Speed>").map(|_| ())
    }
    fn pause(&mut self) -> Result<(), Trouble> {
        self.transport("Pause", "").map(|_| ())
    }
    fn seek(&mut self, ms: u64) -> Result<(), Trouble> {
        self.from = None;
        self.transport("Seek", &format!("<Unit>REL_TIME</Unit><Target>{}</Target>", clock(ms))).map(|_| ())
    }
    fn stop(&mut self) {
        if self.song.take().is_some() {
            let _ = self.transport("Stop", "");
        }
        self.server.withdraw()
    }
    fn volume(&mut self) -> Option<f32> {
        let url = self.device.rendering.as_deref()?;
        let answer = self.ask(url, RENDERING, "GetVolume", "<Channel>Master</Channel>").ok()?;
        let n: u32 = one(&answer, "CurrentVolume")?.parse().ok()?;
        Some((n as f32 / self.loudest as f32).min(1.))
    }
    fn set_volume(&mut self, volume: f32) -> Result<(), Trouble> {
        let Some(url) = self.device.rendering.as_deref() else { return Ok(()) };
        let n = (volume.clamp(0., 1.) * self.loudest as f32).round() as u32;
        // The least that is not silence.
        let n = if volume > 0. { n.max(1) } else { n };
        self.ask(url, RENDERING, "SetVolume", &format!("<Channel>Master</Channel><DesiredVolume>{n}</DesiredVolume>")).map(|_| ())
    }
    fn look(&mut self) -> Result<Look, Trouble> {
        let answer = self.transport("GetTransportInfo", "")?;
        let mut state = match one(&answer, "CurrentTransportState").unwrap_or_default().as_str() {
            "PLAYING" => State::Playing,
            "TRANSITIONING" => State::Loading,
            "PAUSED_PLAYBACK" => State::Paused,
            _ => State::Idle,
        };
        if self.song.is_none() || state == State::Idle {
            return Ok(Look { state, at: None, ours: true });
        }
        // Refused only by those that do not know it.
        let place = match self.transport("GetPositionInfo", "") {
            Ok(place) => place,
            Err(Trouble::Refused) => String::new(),
            Err(e) => return Err(e),
        };
        let ours = one(&place, "TrackURI").is_none_or(|url| !url.contains("://") || self.server.is_ours(&url));
        if !ours {
            // What plays there now is not stopped by us.
            self.song = None;
            self.server.withdraw()
        }
        if state == State::Playing && ours {
            if let Some(from) = self.from.take() {
                // One that cannot do it plays from the start, and the song here follows it.
                let _ = self.seek(from);
                state = State::Loading
            }
        }
        Ok(Look { state, at: one(&place, "RelTime").and_then(|t| span(&t)), ours })
    }
    fn fetches(&self) -> bool {
        self.server.asked() != self.fetched
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version="1.0"?><root xmlns="urn:schemas-upnp-org:device-1-0"><device>
        <deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType><friendlyName>Tom &amp; Ada&#39;s TV</friendlyName>
        <manufacturer>Example</manufacturer><modelName>Example 55</modelName><UDN>uuid:1</UDN><iconList/><serviceList>
        <service><serviceType>urn:schemas-upnp-org:service:RenderingControl:2</serviceType><SCPDURL>rc.xml</SCPDURL><controlURL>/rc</controlURL></service>
        <service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType><controlURL>av/control?x=1&amp;y=2</controlURL></service>
        </serviceList></device></root>"#;

    #[test]
    fn a_device_is_read_as_it_describes_itself() {
        let place = "http://192.168.1.20:8080/dir/d.xml";
        let found = read(place, XML).unwrap();
        assert_eq!((found.name.as_str(), found.about.as_str(), found.id.as_str()), ("Tom & Ada's TV", "Example 55", "uuid:1"));
        let How::Dlna(d) = found.how else { panic!() };
        assert_eq!(d.transport, "http://192.168.1.20:8080/dir/av/control?x=1&y=2");
        assert_eq!((d.rendering.as_deref(), d.range.as_deref(), d.connection), (Some("http://192.168.1.20:8080/rc"), Some("http://192.168.1.20:8080/dir/rc.xml"), None));
        // Nobody is sent elsewhere by it.
        assert!(read(place, &XML.replace("av/control", "http://192.168.1.99/av")).is_none());
        assert!(read(place, &XML.replace("AVTransport", "ContentDirectory")).is_none());
        for n in (0..XML.len()).filter(|n| XML.is_char_boundary(*n)) {
            read(place, &XML[..n]);
        }
    }

    #[test]
    fn a_file_goes_in_a_form_that_the_device_takes() {
        let sink = "http-get:*:audio/mpeg:DLNA.ORG_PN=MP3,http-get:*:audio/x-flac:*,http-get:*:audio/L16;rate=44100;channels=2:DLNA.ORG_PN=LPCM";
        let of = |name: &str, sink: &str| form(Path::new(name), sink);
        assert_eq!(of("a.MP3", sink), (Form::File, "audio/mpeg".into()));
        assert_eq!(of("a.flac", sink), (Form::File, "audio/x-flac".into()));
        assert_eq!(of("a.ogg", sink), (Form::Raw, "audio/L16".into()));
        assert_eq!(of("a.ogg", &format!("{sink},http-get:*:audio/x-wav:*")), (Form::Wav, "audio/x-wav".into()));
        assert_eq!(of("a.ogg", ""), (Form::File, "audio/ogg".into()));
        assert_eq!(of("a.m4a", "http-get:*:*:*"), (Form::File, "audio/mp4".into()))
    }

    #[test]
    fn places_and_signs_survive_the_way() {
        assert_eq!(clock(3_723_900), "1:02:03");
        assert_eq!(span("1:02:03"), Some((3_723_000, 3_723_999)));
        assert_eq!(span("00:00:07.250"), Some((7_250, 7_300)));
        assert_eq!(span("0:00:07.000"), Some((7_000, 7_999)));
        assert_eq!((span("NOT_IMPLEMENTED"), span("0:07"), span("")), (None, None, None));
        let name = "A \"B\" <C> & 'D'\u{1}";
        assert_eq!(plain(&escaped(name)), "A \"B\" <C> & 'D'");
        assert_eq!(plain("AT&T; &#x41; &nope; &"), "AT&T; A &nope; &");
        assert_eq!(one("<a:Sink a='1'>x</a:Sink>", "Sink").as_deref(), Some("x"));
        assert_eq!(one("<Sink/><Sink></Sink>", "Sink"), None)
    }
}
