//! What the sound server, PulseAudio or PipeWire, knows about the streams that play. It does not say how loud they are,
//! so a program counts for as long as its stream runs. Most let it rest in a pause.
use crate::others::{add, client, Ears, Sound};
use pulseaudio::protocol::{read_reply_message, write_command_message, AuthParams, AuthReply, Command, CommandReply, Prop, Props, SetClientNameReply, SinkInputInfo, MAX_VERSION};
use std::io::BufReader;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

/// A server that went away is looked for again after this time.
const AGAIN: Duration = Duration::from_secs(5);

struct Server {
    socket: BufReader<UnixStream>,
    version: u16,
    count: u32,
}
impl Server {
    fn connect() -> Option<Self> {
        Self::greet(UnixStream::connect(pulseaudio::socket_path_from_env()?).ok()?)
    }
    fn greet(socket: UnixStream) -> Option<Self> {
        socket.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
        socket.set_write_timeout(Some(Duration::from_secs(2))).ok()?;
        let cookie = pulseaudio::cookie_path_from_env().and_then(|path| std::fs::read(path).ok()).unwrap_or_default();
        let mut out = Self { socket: BufReader::new(socket), version: MAX_VERSION, count: 0 };
        let hello: AuthReply = out.ask(&Command::Auth(AuthParams { version: MAX_VERSION, supports_shm: false, supports_memfd: false, cookie }))?;
        out.version = hello.version.min(MAX_VERSION);
        let mut props = Props::new();
        props.set(Prop::ApplicationName, c"Rustify");
        let _: SetClientNameReply = out.ask(&Command::SetClientName(props))?;
        Some(out)
    }
    fn ask<T: CommandReply>(&mut self, command: &Command) -> Option<T> {
        self.count += 1;
        write_command_message(self.socket.get_mut(), self.count, command, self.version).ok()?;
        let (count, reply) = read_reply_message(&mut self.socket, self.version).ok()?;
        (count == self.count).then_some(reply)
    }
    fn hear(&mut self) -> Option<Vec<Sound>> {
        let all: Vec<SinkInputInfo> = self.ask(&Command::GetSinkInputInfoList)?;
        let mut out = Vec::new();
        for s in &all {
            let text = |key| s.props.get(key).and_then(|v| std::str::from_utf8(v).ok()).map(|v| v.trim_end_matches('\0'));
            let ours = text(Prop::ApplicationName) == Some("Rustify") || text(Prop::ApplicationId) == Some("rustify");
            // Loops of the server have no client. The desktop marks its own signals.
            if ours || s.client_index.is_none() || matches!(text(Prop::MediaRole), Some("event" | "notification" | "filter")) {
                continue;
            }
            let heard = !s.muted && (!s.has_volume || s.cvolume.channels().iter().any(|v| v.as_u32() > 0));
            if let Some(program) = client(text(Prop::ApplicationName), text(Prop::ApplicationProcessBinary)).filter(|_| !s.corked) {
                add(&mut out, &program, heard)
            }
        }
        Some(out)
    }
}

/// Our own volume there is not asked for, as the server turns nobody down.
pub(crate) fn ears() -> Ears {
    let mut server = Server::connect();
    let mut tried = Instant::now();
    Box::new(move || {
        if server.is_none() && tried.elapsed() > AGAIN {
            tried = Instant::now();
            server = Server::connect()
        }
        let heard = server.as_mut().and_then(Server::hear);
        if heard.is_none() {
            server = None
        }
        (heard.unwrap_or_default(), None)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pulseaudio::protocol::{read_command_message, write_reply_message};
    use std::ffi::CString;
    use std::thread;

    #[test]
    fn the_server_says_who_plays() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let stream = |name: &str, binary: &str, role: &str, corked: bool| {
            let mut props = Props::new();
            for (key, value) in [(Prop::ApplicationName, name), (Prop::ApplicationProcessBinary, binary), (Prop::MediaRole, role)] {
                props.set(key, CString::new(value).unwrap());
            }
            SinkInputInfo { client_index: Some(1), props, corked, ..Default::default() }
        };
        let all = vec![
            stream("Rustify", "rustify", "music", false),
            stream("WEBRTC VoiceEngine", "Discord", "phone", false),
            stream("Firefox", "firefox", "video", true),
            stream("Desktop", "desktop", "event", false),
            SinkInputInfo { client_index: None, ..stream("Loop", "loop", "", false) },
        ];
        let server = thread::spawn(move || {
            let mut socket = BufReader::new(theirs);
            let (seq, _) = read_command_message(&mut socket, MAX_VERSION).unwrap();
            write_reply_message(socket.get_mut(), seq, &AuthReply { version: MAX_VERSION, use_memfd: false, use_shm: false }, MAX_VERSION).unwrap();
            let (seq, _) = read_command_message(&mut socket, MAX_VERSION).unwrap();
            write_reply_message(socket.get_mut(), seq, &SetClientNameReply { client_id: 1 }, MAX_VERSION).unwrap();
            let (seq, _) = read_command_message(&mut socket, MAX_VERSION).unwrap();
            write_reply_message(socket.get_mut(), seq, &all, MAX_VERSION).unwrap();
        });
        let mut us = Server::greet(ours).unwrap();
        let sounds = us.hear().unwrap();
        server.join().unwrap();
        assert_eq!(sounds.iter().map(|s| (s.program.name.as_str(), s.loud)).collect::<Vec<_>>(), [("Discord", true)]);
        assert!(us.hear().is_none(), "it is gone")
    }
}
