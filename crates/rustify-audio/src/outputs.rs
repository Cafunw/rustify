//! Which device the sound comes out of, and which ones there are.
use crate::playback::{Output, Player};
#[cfg(target_os = "linux")]
use crate::pulse;
use cpal::traits::{DeviceTrait, HostTrait};

/// A device that plays sound.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sink {
    pub id: String,
    pub name: String,
}
impl Sink {
    pub(crate) fn of(device: &cpal::Device) -> Option<Self> {
        Some(Self { id: device.id().ok()?.to_string(), name: device.description().ok()?.name().to_owned() })
    }
}

impl Player {
    /// Every device that is there now.
    pub fn sinks() -> Vec<Sink> {
        #[cfg(any(test, feature = "lab"))]
        if crate::playback::silent() {
            return pretend::all().into_iter().map(|name| Sink { id: name.clone(), name }).collect();
        }
        #[cfg(target_os = "linux")]
        if let Some(server) = pulse::connect() {
            return pulse::sinks(&server);
        }
        cpal::default_host().output_devices().map_or_else(|_| Vec::new(), |all| all.filter_map(|d| Sink::of(&d)).collect())
    }
    /// What a song would come out of now that is played on the output `id`, or on the one of the system.
    pub fn sink_for(id: Option<&str>) -> Option<Sink> {
        Output::share(crate::exclusive::split(id).1).ok()?.sink()
    }
    /// What it plays on. Not known where the system does not tell.
    pub fn sink(&self) -> Option<&Sink> {
        self.sink.as_ref()
    }
    /// Whether the device it began on is no longer there. Only Windows ends the stream then: the others move
    /// it to the next device, and nobody is told.
    pub fn is_moved(&self) -> bool {
        #[cfg(target_os = "linux")]
        if let Some(server) = self.server() {
            let all = pulse::sinks(server);
            // An answer without any device says nothing about this one.
            return self.sink.as_ref().is_some_and(|old| !all.is_empty() && all.iter().all(|s| s.id != old.id));
        }
        #[cfg(target_os = "macos")]
        if let Some(old) = &self.sink {
            let all = Self::sinks();
            return !all.is_empty() && all.iter().all(|s| s.id != old.id);
        }
        false
    }
}

/// What the system multiplies the sound by that programs share an output for, `None` where it does not tell or
/// leaves that to the device. It may take a moment.
pub fn system_volume(id: Option<&str>) -> Option<f32> {
    #[cfg(windows)]
    return crate::wasapi::system_volume(id);
    #[cfg(not(windows))]
    {
        let _ = id;
        None
    }
}

/// The devices of the tests and of the lab. The first one is the one that the system plays on.
#[cfg(any(test, feature = "lab"))]
pub mod pretend {
    use std::sync::Mutex;

    static ALL: Mutex<Vec<String>> = Mutex::new(Vec::new());

    pub fn all() -> Vec<String> {
        let mut all = ALL.lock().unwrap_or_else(|e| e.into_inner());
        if all.is_empty() {
            all.extend(["Headphones", "Speakers"].map(String::from))
        }
        all.clone()
    }
    /// Connects a device. The system plays on it from then on if it is to be `first`.
    pub fn plug(name: &str, first: bool) {
        unplug(name);
        let mut all = ALL.lock().unwrap_or_else(|e| e.into_inner());
        let at = if first { 0 } else { all.len() };
        all.insert(at, name.into())
    }
    pub fn unplug(name: &str) {
        let left: Vec<_> = self::all().into_iter().filter(|n| n != name).collect();
        *ALL.lock().unwrap_or_else(|e| e.into_inner()) = left
    }
}
