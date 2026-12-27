//! How far the music steps back while something else is to be heard. That stays over songs, and is not its volume.
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// What is left of the music, and in how many ms it gets there.
#[derive(Debug)]
pub(crate) struct Aside(AtomicU64);

impl Default for Aside {
    fn default() -> Self {
        let out = Self(AtomicU64::new(0));
        out.go(1., Duration::ZERO);
        out
    }
}
impl Aside {
    pub(crate) fn go(&self, gain: f32, over: Duration) {
        let ms = over.as_millis().min(60_000) as u64;
        self.0.store((gain.clamp(0., 1.).to_bits() as u64) << 32 | ms, Ordering::Relaxed)
    }
    fn read(&self) -> (f32, u32) {
        let v = self.0.load(Ordering::Relaxed);
        (f32::from_bits((v >> 32) as u32), v as u32)
    }
    pub(crate) fn gain(&self) -> f32 {
        self.read().0
    }
}

/// The way there, one frame after the other.
pub(crate) struct Steps {
    now: f32,
    to: (f32, u32),
    by: f32,
    left: u32,
}
impl Steps {
    /// A song that begins meanwhile is there at once.
    pub(crate) fn new(shared: &Aside) -> Self {
        let to = shared.read();
        Self { now: to.0, to, by: 0., left: 0 }
    }
    pub(crate) fn follow(&mut self, shared: &Aside, rate: f32) {
        let to = shared.read();
        if to != self.to {
            self.to = to;
            self.left = (to.1 as f32 / 1000. * rate).max(1.) as u32;
            self.by = (to.0 - self.now) / self.left as f32
        }
    }
    pub(crate) fn now(&self) -> f32 {
        self.now
    }
    #[inline]
    pub(crate) fn next(&mut self) -> f32 {
        if self.left > 0 {
            self.left -= 1;
            self.now = if self.left == 0 { self.to.0 } else { self.now + self.by }
        }
        self.now
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_music_steps_back_evenly_and_stays_there() {
        let shared = Aside::default();
        let mut steps = Steps::new(&shared);
        assert_eq!((shared.gain(), steps.next()), (1., 1.));
        shared.go(0.2, Duration::from_millis(100));
        steps.follow(&shared, 1000.);
        let way: Vec<f32> = (0..150).map(|_| steps.next()).collect();
        assert!((way[49] - 0.6).abs() < 0.001 && way[99] == 0.2 && way[149] == 0.2, "{} {}", way[49], way[99]);
        assert!(way.windows(2).all(|w| w[0] - w[1] < 0.0081), "no jump");
        assert_eq!(Steps::new(&shared).next(), 0.2, "the next song does not begin loud");
        // Turned around on the way.
        shared.go(1., Duration::from_millis(100));
        steps.follow(&shared, 1000.);
        (0..50).for_each(|_| _ = steps.next());
        shared.go(0., Duration::from_millis(10));
        steps.follow(&shared, 1000.);
        assert!((steps.next() - 0.54).abs() < 0.001);
        (0..9).for_each(|_| _ = steps.next());
        assert_eq!(steps.now(), 0.);
        shared.go(1., Duration::ZERO);
        steps.follow(&shared, 1000.);
        assert_eq!(steps.next(), 1.)
    }
}
