//! `Rustify play-pause`, `Rustify volume 40` and so on: a second start with an order hands it to the copy that
//! runs, prints the answer and ends. The two talk through a named pipe on Windows and a socket elsewhere, one
//! line of JSON each way. Only the same user of the same session gets through.
use crate::orders::{Answer, Kind, Line, Order, ORDERS};
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

#[derive(serde::Serialize, serde::Deserialize)]
struct Request {
    order: String,
    #[serde(default)]
    value: String,
    #[serde(default)]
    kind: Option<String>,
}
/// No order is longer, in bytes.
const MOST: u64 = 8 * 1024;

/// Takes orders from now on, in the background.
pub fn serve(line: Line) {
    if let Some(at) = imp::address() {
        tokio::spawn(serve_at(at, line));
    }
}
async fn serve_at(at: PathBuf, line: Line) {
    let mut door = loop {
        match imp::Door::open(&at) {
            Ok(door) => break door,
            // The copy before this one may still be on its way out.
            Err(_) => tokio::time::sleep(Duration::from_secs(5)).await,
        }
    };
    let room = std::sync::Arc::new(tokio::sync::Semaphore::new(16));
    loop {
        let Ok(place) = room.clone().acquire_owned().await else { return };
        match door.guest().await {
            Ok(guest) => {
                let line = line.clone();
                tokio::spawn(async move {
                    let _ = welcome(guest, line).await;
                    drop(place)
                });
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
        }
    }
}
async fn welcome(guest: impl AsyncRead + AsyncWrite, line: Line) -> io::Result<()> {
    let (read, mut write) = tokio::io::split(guest);
    let mut read = tokio::io::BufReader::new(read.take(MOST));
    let mut text = String::new();
    tokio::time::timeout(Duration::from_secs(10), read.read_line(&mut text)).await??;
    let request: Option<Request> = serde_json::from_str(&text).ok();
    if request.as_ref().is_some_and(|r| r.order == "events") {
        let mut state = line.follow();
        state.mark_changed();
        let mut byte = [0];
        loop {
            tokio::select! {
                change = state.changed() => if change.is_err() { return Ok(()) },
                // Whoever has heard enough hangs up.
                _ = read.read(&mut byte) => return Ok(()),
            }
            let now = state.borrow_and_update().clone();
            // Nothing is known yet right after the first one asked.
            if !now.status.is_empty() {
                write.write_all((serde_json::to_string(&*now)? + "\n").as_bytes()).await?;
                write.flush().await?
            }
        }
    }
    let order = match &request {
        Some(r) => Order::parse(&r.order, &r.value, r.kind.as_deref().and_then(Kind::parse)),
        None => Err("unreadable order".into()),
    };
    let answer = match order {
        Ok(order) => line.ask(order).await,
        Err(e) => Answer::no(e),
    };
    write.write_all((serde_json::to_string(&answer)? + "\n").as_bytes()).await?;
    write.flush().await?;
    // What was not read yet would be gone with this end of the pipe.
    let _ = tokio::time::timeout(Duration::from_secs(5), read.read(&mut [0])).await;
    Ok(())
}
/// Sends an order and hands every line that comes back to `heard`, until that returns `false`.
fn call(at: &Path, request: &Request, mut heard: impl FnMut(&str) -> bool) -> io::Result<()> {
    let mut line = imp::connect(at)?;
    line.write_all((serde_json::to_string(request)? + "\n").as_bytes())?;
    line.flush()?;
    for text in io::BufReader::new(line).lines() {
        if !heard(&text?) {
            break;
        }
    }
    Ok(())
}

fn help() -> String {
    let wide = ORDERS.iter().map(|o| o.0.len() + o.1.len() + 1).max().unwrap_or_default();
    let mut text = String::from("Controls the copy of Rustify that is running.\n\nUsage: Rustify <command> [value] [--json]\n\n");
    for (name, value, what) in ORDERS {
        text += &format!("  {:wide$}  {what}\n", format!("{name} {value}"))
    }
    text += "\nplay and queue also take --song, --album, --artist or --playlist to say what the name belongs to.";
    text
}
/// What the words after the name of the program ask for: the order, and whether the answer is to be JSON.
/// `None` when they are no order.
fn read(args: &[String]) -> Option<Result<(Request, bool), String>> {
    let first = args.first()?.as_str();
    if ["--help", "-h", "/?"].contains(&first) {
        return Some(Ok((Request { order: "help".into(), value: String::new(), kind: None }, false)));
    }
    // Anything else that a program is started with has other signs in it.
    if first.is_empty() || first.starts_with('-') || !first.chars().all(|c| c.is_ascii_lowercase() || c == '-') {
        return None;
    }
    let (mut json, mut kind, mut value) = (false, None, Vec::new());
    for arg in &args[1..] {
        match arg.strip_prefix("--") {
            Some("json") => json = true,
            Some(k) if Kind::parse(k).is_some() => kind = Some(k.to_owned()),
            Some(_) => return Some(Err(format!("unknown option: {arg}"))),
            None => value.push(arg.as_str()),
        }
    }
    let request = Request { order: first.to_owned(), value: value.join(" "), kind };
    if !["help", "events"].contains(&first) {
        if let Err(e) = Order::parse(first, &request.value, None) {
            return Some(Err(e));
        }
    }
    Some(Ok((request, json)))
}
/// Writes a line, unless nobody reads it any more.
fn say(text: &str) -> bool {
    let mut out = io::stdout().lock();
    writeln!(out, "{text}").and_then(|()| out.flush()).is_ok()
}
fn complain(text: &str) {
    let _ = writeln!(io::stderr(), "{text}");
}
/// Carries out the order this program was started with, and returns the code it ends with. `None` when it was
/// started like any other program.
pub fn command() -> Option<i32> {
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let order = read(&args)?;
    imp::borrow_console();
    let (request, json) = match order {
        Ok(order) => order,
        Err(e) => {
            complain(&format!("{e}\nRustify help lists all commands."));
            return Some(2);
        }
    };
    if request.order == "help" {
        say(&help());
        return Some(0);
    }
    let events = request.order == "events";
    let mut code = 1;
    let done = imp::address().ok_or_else(|| io::ErrorKind::NotFound.into()).and_then(|at| {
        call(&at, &request, |text| {
            if events {
                code = 0;
                return say(text);
            }
            let Ok(answer) = serde_json::from_str::<Answer>(text) else { return false };
            code = if answer.ok { 0 } else { 1 };
            match &answer.data {
                _ if !answer.ok && !json => complain(&answer.message),
                Some(data) if json => _ = say(&data.to_string()),
                Some(serde_json::Value::Array(all)) => all.iter().for_each(|d| _ = say(&device(d))),
                _ if json => _ = say(text),
                _ if !answer.message.is_empty() => _ = say(&answer.message),
                _ => (),
            }
            false
        })
    });
    if done.is_err() && code != 0 {
        complain("Rustify is not running.")
    }
    Some(code)
}
/// A line of the list of devices.
fn device(d: &serde_json::Value) -> String {
    let is = |key: &str| d[key].as_bool() == Some(true);
    let mark = if is("active") { "*" } else { " " };
    let more = if is("here") { " (this computer)" } else if is("available") { "" } else { " (not available)" };
    format!("{mark} {}{more}", d["name"].as_str().unwrap_or_default())
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::{ffi::c_void, fs::File, os::windows::{fs::OpenOptionsExt, io::IntoRawHandle}};
    use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
    use windows::{
        core::{HSTRING, PWSTR},
        Win32::{
            Foundation::{CloseHandle, LocalFree, ERROR_PIPE_BUSY, HANDLE, HLOCAL},
            Security::{
                Authorization::{
                    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
                },
                GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
            },
            Storage::FileSystem::{GetFileType, FILE_TYPE_UNKNOWN},
            System::{
                Console::{AttachConsole, GetStdHandle, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE},
                RemoteDesktop::ProcessIdToSessionId,
                Threading::{GetCurrentProcess, GetCurrentProcessId, OpenProcessToken},
            },
        },
    };

    /// The user this program runs as, as the system writes it.
    fn user() -> Option<String> {
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
            // Eight bytes each, so that the record in it is where it may be.
            let mut room = [0u64; 32];
            let mut size = 0;
            let read = GetTokenInformation(token, TokenUser, Some(room.as_mut_ptr().cast()), size_of_val(&room) as u32, &mut size);
            let _ = CloseHandle(token);
            read.ok()?;
            let mut text = PWSTR::null();
            ConvertSidToStringSidW((*room.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text).ok()?;
            let user = text.to_string().ok();
            LocalFree(Some(HLOCAL(text.0.cast())));
            user
        }
    }
    /// There is one player for each session, as in `instance.rs`.
    pub fn address() -> Option<PathBuf> {
        let mut session = 0;
        unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) }.ok()?;
        Some(format!(r"\\.\pipe\Rustify.Orders.v1.{}.{session}", user()?).into())
    }

    /// Who may open the pipe.
    struct Guests(PSECURITY_DESCRIPTOR);
    unsafe impl Send for Guests {}
    impl Guests {
        /// Only this user, and not from another computer.
        fn own() -> io::Result<Self> {
            let user = user().ok_or(io::ErrorKind::PermissionDenied)?;
            let text = HSTRING::from(format!("D:P(D;;GA;;;NU)(A;;GA;;;{user})"));
            let mut all = PSECURITY_DESCRIPTOR::default();
            unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(&text, SDDL_REVISION_1, &mut all, None) }?;
            Ok(Self(all))
        }
    }
    impl Drop for Guests {
        fn drop(&mut self) {
            unsafe { LocalFree(Some(HLOCAL(self.0 .0))) };
        }
    }
    pub struct Door {
        at: PathBuf,
        guests: Guests,
        next: NamedPipeServer,
    }
    impl Door {
        pub fn open(at: &Path) -> io::Result<Self> {
            let guests = Guests::own()?;
            // Another program that took the name would hear the orders. Then there is no door at all.
            let next = Self::make(at, &guests, true)?;
            Ok(Self { at: at.to_owned(), guests, next })
        }
        fn make(at: &Path, guests: &Guests, first: bool) -> io::Result<NamedPipeServer> {
            let mut rights = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: guests.0 .0,
                bInheritHandle: false.into(),
            };
            let mut how = ServerOptions::new();
            how.first_pipe_instance(first).reject_remote_clients(true);
            // SAFETY: the record and what it points to live until the call returns.
            unsafe { how.create_with_security_attributes_raw(at, (&raw mut rights).cast::<c_void>()) }
        }
        pub async fn guest(&mut self) -> io::Result<NamedPipeServer> {
            self.next.connect().await?;
            let next = Self::make(&self.at, &self.guests, false)?;
            Ok(std::mem::replace(&mut self.next, next))
        }
    }
    pub fn connect(at: &Path) -> io::Result<File> {
        /// `SECURITY_IDENTIFICATION`: the other end may see who calls, but not act as them.
        const SEEN: u32 = 1 << 16;
        let mut tries = 0;
        loop {
            match File::options().read(true).write(true).security_qos_flags(SEEN).open(at) {
                // Between two guests there is a moment without a free end.
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY.0 as i32) && tries < 40 => tries += 1,
                done => return done,
            }
            std::thread::sleep(Duration::from_millis(25))
        }
    }
    /// A program with windows has no console. When nothing else takes its words it writes into the one that it
    /// was called from.
    pub fn borrow_console() {
        // SAFETY: nothing here takes more than handles and a number.
        unsafe {
            let nowhere = |which| !GetStdHandle(which).is_ok_and(|h| GetFileType(h) != FILE_TYPE_UNKNOWN);
            let (out, errors) = (nowhere(STD_OUTPUT_HANDLE), nowhere(STD_ERROR_HANDLE));
            if !(out || errors) || AttachConsole(ATTACH_PARENT_PROCESS).is_err() {
                return;
            }
            let Ok(console) = File::options().read(true).write(true).open("CONOUT$") else { return };
            // It stays open until the program ends, which is soon.
            let console = HANDLE(console.into_raw_handle());
            for (_, which) in [(out, STD_OUTPUT_HANDLE), (errors, STD_ERROR_HANDLE)].into_iter().filter(|w| w.0) {
                let _ = SetStdHandle(which, console);
            }
            if out {
                // It did not wait for this program, and asks for the next command already.
                say("");
            }
        }
    }
}

#[cfg(unix)]
mod imp {
    use super::*;
    use std::os::unix::{
        fs::{DirBuilderExt, PermissionsExt},
        net::UnixStream,
    };
    use tokio::net::UnixListener;

    /// A folder of its own, which nobody else can enter.
    pub fn address() -> Option<PathBuf> {
        Some(crate::user_data::data_dir().join("orders").join("socket"))
    }
    pub struct Door(UnixListener);
    impl Door {
        pub fn open(at: &Path) -> io::Result<Self> {
            let dir = at.parent().ok_or(io::ErrorKind::NotFound)?;
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
            // It may be there already, with other rights.
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
            // One that was left behind. There is no other copy, or this one would have ended by now.
            let _ = std::fs::remove_file(at);
            UnixListener::bind(at).map(Self)
        }
        pub async fn guest(&mut self) -> io::Result<tokio::net::UnixStream> {
            self.0.accept().await.map(|g| g.0)
        }
    }
    pub fn connect(at: &Path) -> io::Result<UnixStream> {
        UnixStream::connect(at)
    }
    pub fn borrow_console() {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orders::Office;

    /// An address that no real copy has.
    fn somewhere() -> PathBuf {
        let name = format!("rustify-test-{}", uuid::Uuid::new_v4().simple());
        if cfg!(windows) { format!(r"\\.\pipe\{name}").into() } else { std::env::temp_dir().join(name).join("socket") }
    }
    fn request(order: &str, value: &str) -> Request {
        Request { order: order.into(), value: value.into(), kind: None }
    }

    #[test]
    fn words_after_the_name_are_an_order_or_not() {
        let read = |line: &str| read(&line.split(' ').map(str::to_owned).collect::<Vec<_>>());
        for other in ["--minimized", "--replace-instance", "--install", r"C:\Music\song.mp3", "song.mp3", "/home/a", "spotify:track:a", ""] {
            assert!(read(other).is_none(), "{other}");
        }
        assert!(super::read(&[]).is_none());
        let good = |line: &str| read(line).unwrap().ok().unwrap();
        let (r, json) = good("play long way --json down --album");
        assert_eq!((r.order.as_str(), r.value.as_str(), r.kind.as_deref(), json), ("play", "long way down", Some("album"), true));
        assert_eq!(good("volume -5").0.value, "-5");
        assert_eq!(good("--help").0.order, "help");
        for bad in ["dance", "volume loud", "play a --fast"] {
            assert!(read(bad).unwrap().is_err(), "{bad}");
        }
        assert!(help().lines().any(|l| l.contains("volume 40 | +5 | -5") && l.contains("percent")));
    }
    #[tokio::test(flavor = "multi_thread")]
    async fn an_order_goes_there_and_an_answer_comes_back() {
        let at = somewhere();
        let office = Office::new();
        let server = tokio::spawn(serve_at(at.clone(), office.line().clone()));
        let heard = office.answer_all();
        let ask = |r: Request| {
            let at = at.clone();
            tokio::task::spawn_blocking(move || {
                let mut said = None;
                for _ in 0..200 {
                    if call(&at, &r, |text| { said = serde_json::from_str::<Answer>(text).ok(); false }).is_ok() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10))
                }
                said.expect("an answer")
            })
        };
        assert!(ask(request("next", "")).await.unwrap().ok);
        assert_eq!(heard.recv_timeout(Duration::from_secs(5)), Ok("next"));
        let said = ask(request("volume", "loud")).await.unwrap();
        assert!(!said.ok && said.message.starts_with("usage"));
        // Several at once, each with its own answer.
        let all: Vec<_> = (0..24).map(|_| ask(request("now-playing", ""))).collect();
        for one in all {
            assert_eq!(one.await.unwrap().data.unwrap()["title"], "Water");
        }
        let texts = tokio::task::spawn_blocking({
            let at = at.clone();
            move || {
                let mut all = Vec::new();
                call(&at, &request("events", ""), |text| { all.push(text.to_owned()); false }).map(|()| all)
            }
        });
        let text = tokio::time::timeout(Duration::from_secs(5), texts).await.expect("in time").unwrap().unwrap();
        assert!(text[0].contains(r#""title":"Water""#) && !text[0].contains("null,null"), "{text:?}");
        server.abort();
        let _ = std::fs::remove_dir_all(at.parent().filter(|_| cfg!(unix)).unwrap_or(Path::new("no such folder")));
    }
    #[cfg(windows)]
    #[tokio::test]
    async fn the_name_of_the_pipe_is_taken_once() {
        let at = somewhere();
        let first = imp::Door::open(&at).unwrap();
        assert!(imp::Door::open(&at).is_err(), "somebody else would answer in its place");
        drop(first);
        assert!(imp::Door::open(&at).is_ok());
        assert!(imp::address().is_some_and(|a| a.to_string_lossy().contains("S-1-")));
    }
}
