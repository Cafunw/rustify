//! How loud the lows, the middle and the highs are of what is heard right now, for signs that move with the music.
//! It looks at the sound that has reached the ear, not at the one the output has taken: a Bluetooth speaker is far
//! behind that.
use crate::eq::EqShared;
use crate::spectrum::CAP;
use std::sync::atomic::Ordering;
use std::time::Instant;
use symphonia::core::dsp::{complex::Complex, fft::Fft};

pub const BANDS: usize = 5;
const N: usize = 2048;
/// Where the bands end, in Hz.
const EDGES: [f32; BANDS + 1] = [30., 150., 450., 1600., 5000., 15000.];
/// No more than so many looks at a time. Between two of them no drum is missed as long as they are close.
const LOOKS: usize = 6;
/// How far below the loudest a band is as good as silent, in dB.
const RANGE: f32 = 26.;
/// Most songs are nearly as loud as they get all the time, and only the loudest should fill a bar.
const CURVE: f32 = 1.8;
/// What counts as loud at least, so that a quiet break stays quiet, and how fast the loudest is forgotten.
const LEAST: f32 = -46.;
const FORGETS: f32 = 2.5;
/// The highs of a song are always far below its lows, but what is still further down is no part of it.
const APART: f32 = 34.;
/// Buffers of the output for which the sound is kept after it was asked for. The window may be drawn only every
/// eighth of a second, and some outputs take five milliseconds at a time.
const LEASE: u32 = 80;

pub struct Bands {
    fft: Fft,
    bins: Vec<Complex>,
    window: Vec<f32>,
    /// Up to here it was looked at.
    last: usize,
    /// The loudest of each band lately, in dB.
    tops: [f32; BANDS],
}
impl Default for Bands {
    fn default() -> Self {
        Self {
            fft: Fft::new(N),
            bins: vec![Complex::new(0., 0.); N],
            window: (0..N).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / N as f32).cos()).collect(),
            last: 0,
            tops: [-24.; BANDS],
        }
    }
}
impl Bands {
    /// The loudest of each band since it was asked last, from 0 to 1. Nothing if no sound came since then, as in
    /// a pause.
    pub fn read(&mut self, eq: &EqShared, now: Instant) -> Option<[f32; BANDS]> {
        let (tap, rate) = (&eq.tap, eq.sample_rate().max(8000) as f32);
        let kept = tap.lease.swap(LEASE, Ordering::Relaxed) > 0;
        let head = tap.head.load(Ordering::Acquire);
        let end = tap.heard(head, now, rate);
        let since = end.wrapping_sub(self.last);
        // Nobody kept the sound until now, so what is there may be from long ago.
        if !kept || since == 0 || since > usize::MAX / 2 {
            if !kept {
                self.last = end
            }
            return None;
        }
        self.last = end;
        let step = (since.min((rate * 0.13) as usize) / LOOKS).max(N / 2);
        let looks = (since / step).clamp(1, LOOKS);
        let mut loud = [0f32; BANDS];
        for look in 0..looks {
            let to = end.wrapping_sub(look * step);
            // The oldest of the ring is being written over.
            if head.wrapping_sub(to) + N * 2 > CAP {
                break;
            }
            for i in 0..N {
                let (l, r) = tap.frame(to.wrapping_sub(N).wrapping_add(i));
                self.bins[i] = Complex::new(l, r).scale(self.window[i])
            }
            self.fft.fft_inplace(&mut self.bins);
            let power = |k: usize| {
                let a = self.bins[k];
                a.re * a.re + a.im * a.im
            };
            let bin = |hz: f32| ((hz * N as f32 / rate).round() as usize).clamp(1, N / 2 - 1);
            for (b, loudest) in loud.iter_mut().enumerate() {
                let (from, to) = (bin(EDGES[b]), bin(EDGES[b + 1]).max(bin(EDGES[b]) + 1));
                *loudest = loudest.max((from..to).map(|k| power(k) + power(N - k)).sum())
            }
        }
        let quiet = FORGETS * since as f32 / rate;
        let db = loud.map(|p| 10. * (p * 4. / (N * N) as f32).max(1e-12).log10());
        for (top, db) in self.tops.iter_mut().zip(db) {
            *top = db.max(*top - quiet)
        }
        let least = (self.tops.iter().copied().fold(f32::MIN, f32::max) - APART).max(LEAST);
        Some(std::array::from_fn(|b| ((db[b] - self.tops[b].max(least) + RANGE) / RANGE).clamp(0., 1.).powf(CURVE)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const RATE: f32 = 48000.;
    fn tone(eq: &EqShared, hz: f32, loud: f32, frames: usize) {
        for i in 0..frames {
            let x = (i as f32 * std::f32::consts::TAU * hz / RATE).sin() * loud;
            eq.tap.push(&[x, -x])
        }
    }
    #[test]
    fn lows_are_on_the_left_and_highs_on_the_right() {
        for (band, hz) in [(0, 80.), (1, 300.), (2, 900.), (3, 3000.), (4, 9000.)] {
            let (eq, mut bands) = (EqShared::new(), Bands::default());
            let now = Instant::now();
            assert_eq!(bands.read(&eq, now), None, "nobody asked for it before");
            assert!(eq.tap.requested());
            tone(&eq, hz, 0.4, 4000);
            let all = bands.read(&eq, now).expect("a sound");
            assert!(all[band] > 0.9 && (0..BANDS).all(|b| b == band || all[b] < all[band]), "{hz} Hz: {all:?}");
            assert_eq!(bands.read(&eq, now), None, "a pause has nothing new");
            // A silent break is still.
            tone(&eq, hz, 0., 8000);
            let all = bands.read(&eq, now).expect("silence is a sound, too");
            tone(&eq, hz, 0., 4000);
            assert!(all.iter().all(|v| *v < 0.35) || bands.read(&eq, now) == Some([0.; BANDS]), "{all:?}");
        }
    }
    #[test]
    fn a_drum_between_two_looks_is_not_missed() {
        let (eq, mut bands) = (EqShared::new(), Bands::default());
        let now = Instant::now();
        bands.read(&eq, now);
        tone(&eq, 80., 0.5, 1500);
        tone(&eq, 80., 0., 2500);
        assert!(bands.read(&eq, now).expect("a sound")[0] > 0.8);
    }
    #[test]
    fn what_is_still_on_its_way_to_the_ear_does_not_count() {
        let (eq, mut bands) = (EqShared::new(), Bands::default());
        let now = Instant::now();
        bands.read(&eq, now);
        // The first frame of this is heard 200 ms from now, as with headphones on Bluetooth.
        eq.tap.starts(now + Duration::from_millis(200));
        tone(&eq, 80., 0.5, 9600);
        assert_eq!(bands.read(&eq, now), None);
        assert_eq!(bands.read(&eq, now + Duration::from_millis(150)), None);
        let all = bands.read(&eq, now + Duration::from_millis(300)).expect("it is there");
        assert!(all[0] > 0.8, "{all:?}");
        // Once all of it was heard there is nothing more.
        assert!(bands.read(&eq, now + Duration::from_millis(900)).is_some());
        assert_eq!(bands.read(&eq, now + Duration::from_millis(1200)), None);
    }
}
