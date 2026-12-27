//! What the mixer of Windows knows about the programs that make sound. It is only asked, and nothing is opened to be
//! heard.
use crate::others::{add, program, Ears, Program, Sound};
use crate::wasapi::Com;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use windows::core::{Interface, HSTRING, PWSTR};
use windows::Win32::Foundation::{CloseHandle, S_OK};
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::*;
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};

/// How often to look for programs that are new. In between only the meters are read.
const LOOKS: Duration = Duration::from_millis(700);
/// About -54 dB. Below it are programs that play silence.
const HEARD: f32 = 0.002;

struct Session {
    control: IAudioSessionControl2,
    volume: ISimpleAudioVolume,
    meter: IAudioMeterInformation,
    /// `None` for our own.
    program: Option<Program>,
}

struct Mixer {
    devices: Option<IMMDeviceEnumerator>,
    sessions: Vec<Session>,
    looked: Option<Instant>,
    /// Whose these are, as reading that from a file takes a while.
    known: HashMap<u32, Option<Program>>,
    own: Option<String>,
    /// Behind everything that needs it, as it goes last.
    _com: Com,
}

/// Belongs to the thread that calls it.
pub(crate) fn ears() -> Ears {
    let com = Com::new();
    let devices = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok();
    let own = path(std::process::id()).and_then(|p| program(&p, None)).map(|p| p.key);
    let mut mixer = Mixer { devices, sessions: Vec::new(), looked: None, known: HashMap::new(), own, _com: com };
    Box::new(move || mixer.hear())
}

impl Mixer {
    fn hear(&mut self) -> (Vec<Sound>, Option<f32>) {
        if self.looked.is_none_or(|at| at.elapsed() >= LOOKS) {
            self.looked = Some(Instant::now());
            self.look();
        }
        let mut out = Vec::new();
        let mut own = None::<f32>;
        for s in &self.sessions {
            let open = unsafe { s.control.GetState() }.is_ok_and(|state| state == AudioSessionStateActive);
            if !open {
                continue;
            }
            let volume = unsafe { if s.volume.GetMute().is_ok_and(|m| m.as_bool()) { 0. } else { s.volume.GetMasterVolume().unwrap_or(1.) } };
            match &s.program {
                Some(p) => add(&mut out, p, volume > 0.01 && unsafe { s.meter.GetPeakValue() }.is_ok_and(|v| v * volume > HEARD)),
                None => own = Some(own.unwrap_or_default().max(volume)),
            }
        }
        (out, own)
    }
    fn look(&mut self) {
        let mut pids = Vec::new();
        self.sessions = self.all(&mut pids).unwrap_or_default();
        self.known.retain(|pid, _| pids.contains(pid));
    }
    fn all(&mut self, pids: &mut Vec<u32>) -> windows::core::Result<Vec<Session>> {
        let mut out = Vec::new();
        let Some(devices) = self.devices.clone() else { return Ok(out) };
        unsafe {
            let devices = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            for n in 0..devices.GetCount()? {
                // One that is just being unplugged says nothing about the others.
                let list = devices.Item(n).and_then(|d| d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)).and_then(|m| m.GetSessionEnumerator());
                let Ok(list) = list else { continue };
                for n in 0..list.GetCount().unwrap_or(0) {
                    let session = list.GetSession(n).and_then(|s| self.session(s, pids));
                    out.extend(session.ok().flatten())
                }
            }
        }
        Ok(out)
    }
    fn session(&mut self, control: IAudioSessionControl, pids: &mut Vec<u32>) -> windows::core::Result<Option<Session>> {
        unsafe {
            let control: IAudioSessionControl2 = control.cast()?;
            if control.IsSystemSoundsSession() == S_OK {
                return Ok(None);
            }
            let pid = control.GetProcessId()?;
            let ours = pid == std::process::id();
            if ours {
                // It is us who step back, so Windows need not turn us down for a call as well.
                let _ = control.SetDuckingPreference(true);
            }
            pids.push(pid);
            let program = if ours { None } else { self.known.entry(pid).or_insert_with(|| path(pid).and_then(|p| program(&p, described(&p)))).clone() };
            // Another Rustify, or one that has no name.
            if !ours && program.as_ref().is_none_or(|p| Some(&p.key) == self.own.as_ref()) {
                return Ok(None);
            }
            Ok(Some(Session { volume: control.cast()?, meter: control.cast()?, control, program }))
        }
    }
}

fn path(pid: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut name = [0u16; 1024];
        let mut len = name.len() as u32;
        let done = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(name.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
        done.ok()?;
        Some(String::from_utf16_lossy(&name[..len as usize]))
    }
}
/// What a file says it is, as the task manager shows it.
fn described(path: &str) -> Option<String> {
    let path = HSTRING::from(path);
    unsafe {
        let size = GetFileVersionInfoSizeW(&path, None);
        if size == 0 {
            return None;
        }
        // The words in it are read as pairs of bytes.
        let mut data = vec![0u32; (size as usize).div_ceil(4)];
        GetFileVersionInfoW(&path, None, size, data.as_mut_ptr() as _).ok()?;
        let read = |what: &str| {
            let (mut at, mut len) = (std::ptr::null_mut(), 0);
            let found = VerQueryValueW(data.as_ptr() as _, &HSTRING::from(what), &mut at, &mut len).as_bool();
            (found && !at.is_null() && len > 0).then_some((at as *const u16, len as usize))
        };
        let (lang, _) = read(r"\VarFileInfo\Translation").filter(|(_, bytes)| *bytes >= 4)?;
        let (text, len) = read(&format!(r"\StringFileInfo\{:04x}{:04x}\FileDescription", *lang, *lang.add(1)))?;
        let text = std::slice::from_raw_parts(text, len);
        Some(String::from_utf16_lossy(text).trim_end_matches('\0').to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_says_what_it_is() {
        let windows = std::env::var("SystemRoot").unwrap();
        assert!(described(&format!(r"{windows}\explorer.exe")).is_some_and(|s| !s.is_empty() && !s.contains('\0')));
        assert_eq!(described(r"C:\nothing\is\here.exe"), None);
        let own = path(std::process::id()).unwrap();
        assert!(own.to_lowercase().ends_with(".exe"));
        assert!(path(0).is_none());
    }
    /// The mixer is asked and not used. Which programs run on this computer is nobody's business.
    #[test]
    fn the_mixer_answers_again_and_again() {
        let mut ears = ears();
        for _ in 0..3 {
            let (sounds, own) = ears();
            assert!(own.is_none(), "nothing plays here");
            assert!(sounds.iter().all(|s| !s.program.key.is_empty() && !s.program.name.is_empty()));
        }
    }
}
