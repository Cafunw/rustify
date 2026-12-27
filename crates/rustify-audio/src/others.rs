//! What other programs can be heard at this moment. Nothing of their sound is read, only how loud it is.
use std::sync::{Arc, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant};

/// Another program that makes sound.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Program {
    /// The name of its file, which is the same tomorrow.
    pub key: String,
    /// What people call it.
    pub name: String,
}

/// A program that has something to play open.
#[derive(Clone, Debug, PartialEq)]
pub struct Sound {
    pub program: Program,
    /// Something comes out of it right now. A call in which nobody speaks is open and not loud.
    pub loud: bool,
}

/// All of that at one moment.
#[derive(Clone, Debug, PartialEq)]
pub struct Around {
    pub sounds: Vec<Sound>,
    /// What the system or another program has left of our own volume, as Windows does for a call. 1 is all of it.
    pub left: f32,
}
impl Default for Around {
    fn default() -> Self {
        Self { sounds: Vec::new(), left: 1. }
    }
}

/// How often it is asked. A signal that is over sooner may not be noticed, and need not be.
const EVERY: Duration = Duration::from_millis(100);

/// Keeps an ear on the other programs until it is dropped.
pub struct Others(Arc<Mutex<(u64, Arc<Around>)>>);

impl Others {
    /// Whether this system tells. macOS does not say which program is heard.
    pub const KNOWN: bool = cfg!(any(windows, target_os = "linux"));

    pub fn watch() -> Self {
        let out = Self(Default::default());
        let to = Arc::downgrade(&out.0);
        thread::spawn(move || listen(to));
        out
    }
    /// What is heard now, and a number that changes with every time it was asked. 0 before the first one.
    pub fn now(&self) -> (u64, Arc<Around>) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// Asks the system for the sounds of the others, and for our own volume in its mixer if we are in there.
pub(crate) type Ears = Box<dyn FnMut() -> (Vec<Sound>, Option<f32>)>;

#[cfg(windows)]
use crate::sessions::ears as of_the_system;
#[cfg(target_os = "linux")]
use crate::streams::ears as of_the_system;
#[cfg(not(any(windows, target_os = "linux")))]
fn of_the_system() -> Ears {
    Box::new(Default::default)
}
fn ears() -> Ears {
    #[cfg(any(test, feature = "lab"))]
    if crate::playback::silent() {
        return Box::new(|| (pretend::all(), None));
    }
    of_the_system()
}

fn listen(to: Weak<Mutex<(u64, Arc<Around>)>>) {
    let mut ears = ears();
    let mut own = Own::default();
    while let Some(to) = to.upgrade() {
        let (sounds, volume) = ears();
        let left = own.left(sounds.iter().any(|s| s.loud), volume, Instant::now());
        let around = Around { sounds, left };
        {
            let mut now = to.lock().unwrap_or_else(|e| e.into_inner());
            now.0 += 1;
            // Mostly nothing has changed.
            if *now.1 != around {
                now.1 = Arc::new(around)
            }
        }
        drop(to);
        thread::sleep(EVERY)
    }
}

/// How long after the last sound our volume in the mixer of the system is again the one that somebody wants.
const SETTLES: Duration = Duration::from_secs(3);

/// Our own volume in the mixer of the system, where others may turn it down as well.
#[derive(Default)]
struct Own {
    usual: Option<f32>,
    last: Option<Instant>,
}
impl Own {
    /// What the volume that the mixer has now is of the usual one. `loud` when another program is heard.
    fn left(&mut self, loud: bool, volume: Option<f32>, now: Instant) -> f32 {
        if loud {
            self.last = Some(now)
        }
        if self.last.is_none_or(|at| now.duration_since(at) > SETTLES) || self.usual.is_none() {
            self.usual = volume
        }
        match (volume, self.usual) {
            // Turned off in the mixer nothing of that can be made good.
            (Some(volume), Some(usual)) if usual >= 0.01 => (volume / usual).clamp(0.01, 1.),
            _ => 1.,
        }
    }
}

/// Sounds of Windows itself, besides those it plays as its own.
#[cfg(any(windows, test))]
const OF_THE_SYSTEM: [&str; 9] = [
    "explorer.exe", "shellexperiencehost.exe", "startmenuexperiencehost.exe", "searchhost.exe", "systemsettings.exe", "lockapp.exe", "svchost.exe", "audiodg.exe",
    "rundll32.exe",
];

/// The program behind a file and what it says about itself.
#[cfg(any(windows, test))]
pub(crate) fn program(path: &str, described: Option<String>) -> Option<Program> {
    let file = path.rsplit(['\\', '/']).next()?;
    let key = file.to_lowercase();
    if key.is_empty() || OF_THE_SYSTEM.contains(&key.as_str()) {
        return None;
    }
    let plain = file.get(..file.len().saturating_sub(4)).filter(|_| key.ends_with(".exe")).unwrap_or(file);
    let described = described.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty() && s.chars().count() <= 40);
    Some(Program { key, name: described.unwrap_or_else(|| capital(plain)) })
}

/// The program behind a stream of the sound server, by the names it gave itself.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn client(name: Option<&str>, binary: Option<&str>) -> Option<Program> {
    // What a program is built with, and not the program.
    let name = name.map(str::trim).filter(|n| !n.is_empty() && !n.starts_with("WEBRTC") && !n.starts_with("ALSA plug-in") && !n.starts_with("PipeWire ALSA"));
    let binary = binary.map(|b| b.rsplit('/').next().unwrap_or(b).trim()).filter(|b| !b.is_empty());
    let key = binary.or(name)?.to_lowercase();
    Some(Program { name: name.map_or_else(|| capital(binary.unwrap_or_default()), str::to_owned), key })
}
#[cfg(any(windows, target_os = "linux", test))]
fn capital(s: &str) -> String {
    let mut chars = s.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}
/// One entry for every program, however many sounds it has.
#[cfg(any(windows, target_os = "linux", test))]
pub(crate) fn add(sounds: &mut Vec<Sound>, program: &Program, loud: bool) {
    match sounds.iter_mut().find(|s| s.program.key == program.key) {
        Some(s) => s.loud |= loud,
        None => sounds.push(Sound { program: program.clone(), loud }),
    }
}

/// The other programs of the tests and of the lab.
#[cfg(any(test, feature = "lab"))]
pub mod pretend {
    use super::*;

    static ALL: Mutex<Vec<Sound>> = Mutex::new(Vec::new());

    /// From now on `name` can be heard, or is only open.
    pub fn sounds(name: &str, loud: bool) {
        quiet(name);
        let program = Program { key: format!("{}.exe", name.to_lowercase()), name: name.into() };
        ALL.lock().unwrap_or_else(|e| e.into_inner()).push(Sound { program, loud })
    }
    /// It is closed.
    pub fn quiet(name: &str) {
        ALL.lock().unwrap_or_else(|e| e.into_inner()).retain(|s| s.program.name != name)
    }
    pub(super) fn all() -> Vec<Sound> {
        ALL.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_has_the_name_that_people_know() {
        let of = |path: &str, about: Option<&str>| program(path, about.map(Into::into)).map(|p| (p.key, p.name));
        let some = |key: &str, name: &str| Some((key.to_owned(), name.to_owned()));
        assert_eq!(of(r"C:\Apps\Discord\app-1.0\Discord.exe", Some("Discord")), some("discord.exe", "Discord"));
        assert_eq!(of(r"C:\Program Files\Google\Chrome.EXE", Some("Google Chrome ")), some("chrome.exe", "Google Chrome"));
        assert_eq!(of(r"D:\games\skylark.exe", Some("  ")), some("skylark.exe", "Skylark"), "it says nothing about itself");
        assert_eq!(of(r"D:\games\skylark.exe", Some(&"very ".repeat(20))), some("skylark.exe", "Skylark"));
        assert_eq!([of(r"C:\Windows\explorer.exe", Some("Windows Explorer")), of("", None), of(r"C:\", None)], [None, None, None]);

        let of = |name: &str, binary: &str| client(Some(name), Some(binary)).map(|p| (p.key, p.name));
        assert_eq!(of("Firefox", "firefox"), some("firefox", "Firefox"));
        assert_eq!(of("WEBRTC VoiceEngine", "Discord"), some("discord", "Discord"));
        assert_eq!(of("ALSA plug-in [mpv]", "/usr/bin/mpv"), some("mpv", "Mpv"));
        assert_eq!(of("Mumble", ""), some("mumble", "Mumble"));
        assert_eq!(of("", ""), None);
    }
    #[test]
    fn many_sounds_of_one_program_are_one() {
        let of = |key: &str| Program { key: key.into(), name: key.into() };
        let mut all = Vec::new();
        for (key, loud) in [("a", false), ("b", false), ("a", true), ("a", false)] {
            add(&mut all, &of(key), loud)
        }
        assert_eq!(all, [Sound { program: of("a"), loud: true }, Sound { program: of("b"), loud: false }]);
    }
    #[test]
    fn what_others_took_of_the_volume_is_known() {
        let (start, mut own) = (Instant::now(), Own::default());
        let at = |s: f32| start + Duration::from_secs_f32(s);
        // The listener has 80 % in the mixer.
        assert_eq!(own.left(false, Some(0.8), at(0.)), 1.);
        assert_eq!(own.left(true, Some(0.8), at(1.)), 1.);
        assert!((own.left(true, Some(0.16), at(1.5)) - 0.2).abs() < 0.001, "Windows makes room for a call");
        assert!((own.left(false, Some(0.16), at(3.)) - 0.2).abs() < 0.001, "a pause to breathe");
        assert_eq!(own.left(false, Some(0.8), at(5.)), 1.);
        // Turned down by hand while it is quiet.
        assert_eq!(own.left(false, Some(0.4), at(9.)), 1.);
        assert_eq!(own.left(true, Some(0.4), at(10.)), 1.);
        // Our stream begins while somebody speaks already.
        let mut own = Own::default();
        assert_eq!([own.left(true, None, at(0.)), own.left(true, Some(0.5), at(1.)), own.left(true, Some(0.), at(2.))], [1., 1., 0.01]);
        assert_eq!(Own::default().left(true, Some(0.), at(0.)), 1.);
    }
    #[test]
    fn the_other_programs_are_followed() {
        let others = Others::watch();
        let heard = |what: &dyn Fn(&Around) -> bool| {
            let start = Instant::now();
            while !what(&others.now().1) {
                assert!(start.elapsed() < Duration::from_secs(5), "{:?}", others.now());
                thread::sleep(Duration::from_millis(5))
            }
        };
        let loud = |around: &Around| around.sounds.iter().find(|s| s.program.name == "Skylark").map(|s| s.loud);
        heard(&|a| loud(a).is_none());
        pretend::sounds("Skylark", true);
        heard(&|a| loud(a) == Some(true));
        pretend::sounds("Skylark", false);
        heard(&|a| loud(a) == Some(false));
        pretend::quiet("Skylark");
        heard(&|a| loud(a).is_none());
        assert!(others.now().0 > 2)
    }
}
