//! A device of Windows that Rustify has alone. What is asked for and in which order is in `exclusive.rs`.
use crate::exclusive::{negotiate, period_of, run, Door, Format, Hub, Refusal, Sink, Trouble, KEEP};
use crate::playback::mmcss;
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration;
use windows::core::{HRESULT, HSTRING};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

/// ENDPOINT_HARDWARE_SUPPORT_VOLUME
const OWN_VOLUME: u32 = 1;
/// Longer than any driver takes to open. After that the music goes another way.
const PATIENCE: Duration = Duration::from_secs(5);

/// COM for this thread, for as long as it is needed.
pub(crate) struct Com(bool);
impl Com {
    pub(crate) fn new() -> Self {
        // It may be there already, in one way or the other.
        Self(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() }
        }
    }
}

/// The device an output of cpal stands for, or the one that Windows uses for music. One that is not there is an
/// error: nobody wants the speakers taken from all other programs because the headphones are gone.
fn device(id: Option<&str>) -> windows::core::Result<IMMDevice> {
    unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let Some(id) = id else { return all.GetDefaultAudioEndpoint(eRender, eConsole) };
        let device = all.GetDevice(&HSTRING::from(id.split_once(':').map_or(id, |(_, id)| id)))?;
        if device.GetState()? == DEVICE_STATE_ACTIVE { Ok(device) } else { Err(AUDCLNT_E_DEVICE_INVALIDATED.into()) }
    }
}
fn name(device: &IMMDevice) -> Option<String> {
    unsafe {
        let id = device.GetId().ok()?;
        let text = id.to_string().ok();
        CoTaskMemFree(Some(id.0 as _));
        text
    }
}
/// The device that Windows uses for music now.
pub(crate) fn usual() -> Option<String> {
    let _com = Com::new();
    let id = name(&device(None).ok()?);
    id
}

/// The volume of an output, unless the device turns the sound down itself.
fn volume_of(device: &IMMDevice) -> Option<IAudioEndpointVolume> {
    unsafe {
        let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
        (volume.QueryHardwareSupport().ok()? & OWN_VOLUME == 0).then_some(volume)
    }
}
/// What Windows would multiply the sound by.
fn level(volume: &IAudioEndpointVolume) -> Option<f32> {
    unsafe {
        if volume.GetMute().is_ok_and(|m| m.as_bool()) {
            return Some(0.);
        }
        Some(factor(volume.GetMasterVolumeLevel().ok()?))
    }
}
pub(crate) fn system_volume(id: Option<&str>) -> Option<f32> {
    let _com = Com::new();
    let volume = volume_of(&device(id).ok()?)?;
    level(&volume)
}
fn factor(db: f32) -> f32 {
    10f32.powf(db.min(0.) / 20.)
}
/// Follows the volume of Windows for as long as the device is ours.
fn follow(hub: &Arc<Hub>, id: Option<String>) {
    let hub = Arc::downgrade(hub);
    thread::spawn(move || {
        let _com = Com::new();
        let Some(volume) = device(id.as_deref()).ok().as_ref().and_then(volume_of) else { return };
        while let (Some(hub), Some(level)) = (hub.upgrade(), level(&volume)) {
            if !hub.turn(level) {
                return;
            }
            drop(hub);
            thread::sleep(Duration::from_millis(80))
        }
    });
}

fn refusal(code: HRESULT) -> Option<Refusal> {
    match code {
        AUDCLNT_E_DEVICE_IN_USE => Some(Refusal::InUse),
        AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED => Some(Refusal::Forbidden),
        AUDCLNT_E_DEVICE_INVALIDATED | AUDCLNT_E_SERVICE_NOT_RUNNING => Some(Refusal::Failed),
        _ => None,
    }
}

struct Endpoint {
    device: IMMDevice,
    channels: u16,
    periods: [i64; 2],
    /// The one that was opened last.
    client: Option<IAudioClient>,
}
impl Endpoint {
    fn new(device: IMMDevice) -> Result<Self, Refusal> {
        let mut out = Self { device, channels: 2, periods: [100_000, 0], client: None };
        let client = out.activate().map_err(|e| refusal(e.code()).unwrap_or(Refusal::Failed))?;
        unsafe {
            if let Ok(mix) = client.GetMixFormat() {
                out.channels = (*mix).nChannels;
                CoTaskMemFree(Some(mix as _))
            }
            let [usual, least] = &mut out.periods;
            let _ = client.GetDevicePeriod(Some(usual), Some(least));
        }
        out.client = Some(client);
        Ok(out)
    }
    fn activate(&self) -> windows::core::Result<IAudioClient> {
        unsafe { self.device.Activate(CLSCTX_ALL, None) }
    }
    /// Starts what `open` has opened, beginning with silence.
    fn start(&mut self, frames: u32, format: &Format) -> Option<Playing> {
        let client = self.client.take()?;
        unsafe {
            let event = CreateEventW(None, false, false, None).ok()?;
            let mut out = Playing { client, render: None, event, frames, frame: format.frame() };
            out.client.SetEventHandle(event).ok()?;
            let render: IAudioRenderClient = out.client.GetService().ok()?;
            render.GetBuffer(frames).ok()?;
            render.ReleaseBuffer(frames, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32).ok()?;
            out.client.Start().ok()?;
            out.render = Some(render);
            Some(out)
        }
    }
}
impl Door for Endpoint {
    fn channels(&self) -> u16 {
        self.channels
    }
    fn periods(&self) -> [i64; 2] {
        self.periods
    }
    fn takes(&mut self, f: &Format) -> Result<bool, Refusal> {
        if self.client.is_none() {
            self.client = self.activate().ok()
        }
        let Some(client) = &self.client else { return Err(Refusal::Failed) };
        let answer = unsafe { client.IsFormatSupported(AUDCLNT_SHAREMODE_EXCLUSIVE, f.wave().as_ptr() as _, None) };
        match refusal(answer) {
            Some(no) => Err(no),
            // S_FALSE would be a format close to it.
            None => Ok(answer.0 == 0),
        }
    }
    fn open(&mut self, f: &Format, period: i64) -> Result<u32, Trouble> {
        // One that was asked to open and did not cannot be asked again.
        self.client = None;
        let client = self.activate().map_err(|e| refusal(e.code()).map_or(Trouble::Format, Trouble::Refused))?;
        unsafe {
            let opened = client.Initialize(AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, period, period, f.wave().as_ptr() as _, None);
            let trouble = |e: windows::core::Error| match e.code() {
                AUDCLNT_E_INVALID_DEVICE_PERIOD | AUDCLNT_E_BUFFER_SIZE_ERROR | AUDCLNT_E_BUFDURATION_PERIOD_NOT_EQUAL => Trouble::Period,
                code => refusal(code).map_or(Trouble::Format, Trouble::Refused),
            };
            if let Err(e) = opened {
                if e.code() == AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED {
                    return Err(client.GetBufferSize().map_or_else(trouble, Trouble::Unaligned));
                }
                return Err(trouble(e));
            }
            let frames = client.GetBufferSize().map_err(trouble)?;
            self.client = Some(client);
            Ok(frames)
        }
    }
}

struct Playing {
    client: IAudioClient,
    render: Option<IAudioRenderClient>,
    event: HANDLE,
    frames: u32,
    frame: usize,
}
impl Sink for Playing {
    fn write(&mut self, bytes: &[u8]) -> bool {
        let Some(render) = &self.render else { return false };
        let size = self.frames as usize * self.frame;
        unsafe {
            // One that says nothing for so long was unplugged, or the computer slept.
            if WaitForSingleObject(self.event, 2000) != WAIT_OBJECT_0 {
                return false;
            }
            let Ok(to) = render.GetBuffer(self.frames) else { return false };
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), to, size.min(bytes.len()));
            render.ReleaseBuffer(self.frames, 0).is_ok()
        }
    }
}
impl Drop for Playing {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
            self.render = None;
            let _ = CloseHandle(self.event);
        }
    }
}

/// Opens a device for music of `rate` and keeps it on a thread of its own.
pub(crate) fn start(id: Option<&str>, rate: u32) -> Result<Arc<Hub>, Refusal> {
    let (tx, rx) = mpsc::channel();
    let id = id.map(str::to_owned);
    let thread = thread::spawn(move || {
        let _com = Com::new();
        let opened = || {
            let device = device(id.as_deref()).map_err(|_| Refusal::Failed)?;
            let volume = volume_of(&device).as_ref().and_then(level);
            let name = name(&device).unwrap_or_default();
            let mut door = Endpoint::new(device)?;
            let (format, frames) = negotiate(&mut door, rate)?;
            let sink = door.start(frames, &format).ok_or(Refusal::Failed)?;
            let hub = Arc::new(Hub::new(id.as_deref(), rate, format, frames, volume.unwrap_or(1.), name));
            if volume.is_some() {
                follow(&hub, id.clone())
            }
            Ok((door, sink, hub))
        };
        let (mut door, sink, hub) = match opened() {
            Ok(all) => all,
            Err(no) => {
                let _ = tx.send(Err(no));
                return;
            }
        };
        // Nobody waits any more, so nobody would ever close it.
        if tx.send(Ok(hub.clone())).is_err() {
            return;
        }
        let mut boost = mmcss::Boost::new();
        boost.ensure();
        let (format, period) = (hub.format, period_of(hub.frames(), hub.format.rate));
        run(&hub, Some(sink), KEEP, || {
            let frames = door.open(&format, period).ok().filter(|n| *n == hub.frames())?;
            door.start(frames, &format)
        })
    });
    let hub = rx.recv_timeout(PATIENCE).unwrap_or(Err(Refusal::Failed))?;
    hub.runs_on(thread);
    Ok(hub)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_volume_is_read_the_way_windows_means_it() {
        assert_eq!([factor(0.), factor(-20.), factor(3.)], [1., 0.1, 1.]);
        assert!(factor(-96.) < 1e-4);
    }
    #[test]
    fn a_device_that_is_gone_is_not_replaced_by_another_one() {
        // This only asks for it, and opens nothing.
        let _com = Com::new();
        for id in ["wasapi:{0.0.0.00000000}.{00000000-0000-0000-0000-000000000000}", "wasapi:", "nothing"] {
            assert!(device(Some(id)).is_err(), "{id}")
        }
    }
    #[test]
    fn a_no_of_windows_has_a_reason() {
        assert_eq!(refusal(AUDCLNT_E_DEVICE_IN_USE), Some(Refusal::InUse));
        assert_eq!(refusal(AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED), Some(Refusal::Forbidden));
        assert_eq!([refusal(AUDCLNT_E_UNSUPPORTED_FORMAT), refusal(HRESULT(0))], [None; 2]);
    }
}
