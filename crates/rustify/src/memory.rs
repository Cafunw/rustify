//! Memory that was freed goes back to the system, instead of waiting in the heap for the next time.

/// For an app that goes on without a window: what it does not touch any more leaves the RAM, too.
pub fn give_back() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::{
            Memory::{GetProcessHeap, HeapCompact, HeapOptimizeResources, HeapSetInformation, HEAP_FLAGS},
            Threading::{GetCurrentProcess, SetProcessWorkingSetSize},
        };
        // HEAP_OPTIMIZE_RESOURCES_INFORMATION: its version and no flags.
        let info = [1u32, 0];
        let _ = HeapSetInformation(None, HeapOptimizeResources, Some(&info as *const _ as _), size_of_val(&info));
        if let Ok(heap) = GetProcessHeap() {
            HeapCompact(heap, HEAP_FLAGS(0));
        }
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        malloc_trim(0);
    }
    #[cfg(target_os = "macos")]
    unsafe {
        extern "C" {
            fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
        }
        malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
    }
}

/// Gives memory back while the window stays open. The start of the app and of its graphics driver, and
/// every page that was looked at, leave much in the RAM that is not touched again.
#[derive(Default)]
pub struct Tidy {
    /// When the listener last did something, and when this last looked at how much there is.
    used: f64,
    looked: f64,
}
/// Nobody waits for the next frame once nothing was touched for so many seconds.
const QUIET: f64 = 8.;
/// The least time from one look to the next, in seconds.
const PAUSE: f64 = 60.;
/// What the app needs all the time is less than this, so there is nothing to win below it.
const ENOUGH: usize = 64 << 20;

impl Tidy {
    /// Whether to look now. `used` tells that the listener does something, or waits for something.
    fn due(&mut self, now: f64, used: bool) -> bool {
        if used {
            self.used = now
        }
        let due = now - self.used >= QUIET && (self.looked == 0. || now - self.looked >= PAUSE);
        if due {
            self.looked = now
        }
        due
    }
    pub fn tick(&mut self, now: f64, used: bool) {
        if self.due(now, used) && resident().is_some_and(|bytes| bytes > ENOUGH) {
            // Not here, or the window would stand still for it.
            std::thread::spawn(give_back);
        }
    }
}

/// How much of the RAM only this program uses, as the Task Manager shows it. `None` where the system
/// takes care of that on its own.
fn resident() -> Option<usize> {
    #[cfg(windows)]
    {
        use windows::Win32::System::{ProcessStatus::*, Threading::GetCurrentProcess};
        let mut own = PROCESS_MEMORY_COUNTERS_EX2 { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32, ..Default::default() };
        // SAFETY: the struct is as large as its `cb` says. Windows before 10 22H2 does not know it.
        let read = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut own as *mut _ as *mut PROCESS_MEMORY_COUNTERS, own.cb) };
        read.as_bool().then_some(own.PrivateWorkingSetSize)
    }
    #[cfg(not(windows))]
    None
}

#[test]
fn memory_is_given_back_when_nothing_happens() {
    let mut tidy = Tidy::default();
    assert!(!tidy.due(1., true) && !tidy.due(5., false), "the app was only just used");
    assert!(tidy.due(9., false), "the start is over");
    assert!(!tidy.due(30., false), "it was only just done");
    assert!(!tidy.due(70., true) && !tidy.due(75., false), "somebody is there again");
    assert!(tidy.due(78., false));
}
