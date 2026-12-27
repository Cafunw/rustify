//! While music plays on this computer it does not go to sleep by itself, so that a long list is not cut off in the
//! night. The screen still turns off and locks, and a pause lets the computer sleep again.
use super::*;

/// Has the player keep the computer awake, or no longer.
pub fn watch(extra: &Extras) -> PlayerCommand {
    PlayerCommand::Watch((!extra.may_sleep).then(keeper))
}
impl Desk {
    pub fn awake_setting(&mut self, ui: &mut Ui) {
        if self.setting_switch(ui, tr("Keep the computer awake while music plays"), !self.extra.may_sleep) {
            self.extra.may_sleep ^= true;
            self.player.send(watch(&self.extra));
            self.save()
        }
        if self.v.settings_query.trim().is_empty() {
            ui.styled_text(tr("The screen still turns off and locks as usual."), TextStyle::new(14.).wrap(ui.available_width()), muted_color());
        }
    }
}
/// Keeps the computer awake from `true` to `false`, or until it is dropped.
fn keeper() -> Box<dyn FnMut(bool) + Send> {
    let mut held = Held::default();
    Box::new(move |on| held.set(on))
}

/// Tests only write down what they would do.
#[cfg(test)]
pub use pretend::HELD;
#[cfg(test)]
use pretend::Held;
#[cfg(test)]
mod pretend {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

    pub static HELD: AtomicBool = AtomicBool::new(false);
    #[derive(Default)]
    pub struct Held;
    impl Held {
        pub fn set(&mut self, on: bool) {
            HELD.store(on, Relaxed)
        }
    }
    impl Drop for Held {
        fn drop(&mut self) {
            HELD.store(false, Relaxed)
        }
    }
}

#[cfg(all(windows, not(test)))]
use request::Held;
#[cfg(windows)]
mod request {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Power::{PowerClearRequest, PowerCreateRequest, PowerRequestSystemRequired, PowerSetRequest};
    use windows::Win32::System::Threading::{POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0};

    /// `powercfg /requests` shows it with its reason.
    #[derive(Default)]
    pub struct Held(Option<isize>);
    impl Held {
        #[cfg_attr(test, allow(dead_code))]
        pub fn set(&mut self, on: bool) {
            self.release();
            if on {
                self.0 = Self::ask(super::why())
            }
        }
        pub fn ask(why: &str) -> Option<isize> {
            let mut why: Vec<u16> = why.encode_utf16().chain([0]).collect();
            let context = REASON_CONTEXT { Version: 0, Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING, Reason: REASON_CONTEXT_0 { SimpleReasonString: PWSTR(why.as_mut_ptr()) } };
            // The text is only read while the request is made.
            let handle = unsafe { PowerCreateRequest(&context) }.ok()?;
            if unsafe { PowerSetRequest(handle, PowerRequestSystemRequired) }.is_err() {
                _ = unsafe { CloseHandle(handle) };
                return None;
            }
            Some(handle.0 as isize)
        }
        pub fn release(&mut self) -> bool {
            let Some(handle) = self.0.take().map(|h| HANDLE(h as *mut _)) else { return false };
            unsafe { PowerClearRequest(handle, PowerRequestSystemRequired).is_ok() & CloseHandle(handle).is_ok() }
        }
    }
    impl Drop for Held {
        fn drop(&mut self) {
            self.release();
        }
    }

    #[test]
    fn the_system_takes_the_request_and_gives_it_back() {
        let mut held = Held(Held::ask("A test"));
        assert!(held.0.is_some());
        assert!(held.release() && !held.release());
    }
}

#[cfg(all(target_os = "macos", not(test)))]
use assertion::Held;
#[cfg(all(target_os = "macos", not(test)))]
mod assertion {
    use objc2_foundation::NSString;
    use std::ffi::c_void;

    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        // Its texts are CFString, which NSString is as well.
        fn IOPMAssertionCreateWithName(kind: *const c_void, level: u32, name: *const c_void, id: *mut u32) -> i32;
        fn IOPMAssertionRelease(id: u32) -> i32;
    }
    const ON: u32 = 255;

    /// `pmset -g assertions` shows it with its reason.
    #[derive(Default)]
    pub struct Held(Option<u32>);
    impl Held {
        pub fn set(&mut self, on: bool) {
            if let Some(id) = self.0.take() {
                unsafe { IOPMAssertionRelease(id) };
            }
            if on {
                let (kind, name) = (NSString::from_str("PreventUserIdleSystemSleep"), NSString::from_str(super::why()));
                let text = |s: &NSString| s as *const NSString as *const c_void;
                let mut id = 0;
                let done = unsafe { IOPMAssertionCreateWithName(text(&kind), ON, text(&name), &mut id) } == 0;
                self.0 = done.then_some(id)
            }
        }
    }
    impl Drop for Held {
        fn drop(&mut self) {
            self.set(false)
        }
    }
}

#[cfg(all(target_os = "linux", not(test)))]
use inhibit::Held;
#[cfg(all(target_os = "linux", not(test)))]
mod inhibit {
    use std::collections::HashMap;
    use std::sync::mpsc;
    use zbus::blocking::Connection;
    use zbus::zvariant::{OwnedFd, OwnedObjectPath, Value};

    /// The bus may take its time to answer, and the player is not to wait for it.
    #[derive(Default)]
    pub struct Held(Option<mpsc::Sender<bool>>);
    impl Held {
        pub fn set(&mut self, on: bool) {
            let asks = self.0.get_or_insert_with(|| {
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    let mut lock = None;
                    while let Ok(on) = rx.recv() {
                        lock = if on { lock.or_else(Lock::ask) } else { None }
                    }
                });
                tx
            });
            _ = asks.send(on)
        }
    }

    enum Lock {
        /// The desktop, which has its own idea of when to sleep.
        Portal(Connection, OwnedObjectPath),
        /// Where there is none, it is the system that would send the computer to sleep. Open as long as it holds.
        Login { _open: OwnedFd },
    }
    impl Lock {
        fn ask() -> Option<Self> {
            Self::portal().or_else(|_| Self::login()).inspect_err(|e| eprintln!("stay awake: {e}")).ok()
        }
        fn portal() -> zbus::Result<Self> {
            // 4 is the sleep. 8 would be the screen.
            const SUSPEND: u32 = 4;
            let bus = Connection::session()?;
            let options = HashMap::from([("reason", Value::from(super::why()))]);
            let answer = bus.call_method(
                Some("org.freedesktop.portal.Desktop"), "/org/freedesktop/portal/desktop",
                Some("org.freedesktop.portal.Inhibit"), "Inhibit", &("", SUSPEND, options),
            )?;
            let request = answer.body().deserialize::<OwnedObjectPath>()?;
            Ok(Self::Portal(bus, request))
        }
        fn login() -> zbus::Result<Self> {
            let bus = Connection::system()?;
            let answer = bus.call_method(
                Some("org.freedesktop.login1"), "/org/freedesktop/login1",
                Some("org.freedesktop.login1.Manager"), "Inhibit", &("idle", "Rustify", super::why(), "block"),
            )?;
            Ok(Self::Login { _open: answer.body().deserialize::<OwnedFd>()? })
        }
    }
    impl Drop for Lock {
        fn drop(&mut self) {
            if let Self::Portal(bus, request) = self {
                _ = bus.call_method(Some("org.freedesktop.portal.Desktop"), request.as_str(), Some("org.freedesktop.portal.Request"), "Close", &());
            }
        }
    }
}

/// What the system tells somebody who asks what keeps it awake.
#[cfg(not(test))]
fn why() -> &'static str {
    tr("Music is playing")
}
#[cfg(all(test, windows))]
fn why() -> &'static str {
    "A test"
}
