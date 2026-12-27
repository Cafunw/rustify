//! A finer look at the sound than [`Bands`](crate::Bands) takes, for pictures that fill the window: how loud each of
//! many tones is at the moment it reaches the ear, and when a drum is hit.
use crate::eq::EqShared;
use crate::spectrum::CAP;
use std::sync::atomic::Ordering;
use std::time::Instant;
use symphonia::core::dsp::{complex::Complex, fft::Fft};

/// How many tones, from the lowest to the highest.
pub const TONES: usize = 48;
const N: usize = 4096;
const LOWEST: f32 = 36.;
const HIGHEST: f32 = 15000.;
/// How far below the loudest around it a tone is as good as silent, in dB.
const RANGE: f32 = 30.;
const CURVE: f32 = 1.5;
/// What counts as loud at least, so that a quiet break stays quiet, and how fast the loudest is forgotten, in dB.
const LEAST: f32 = -52.;
const FORGETS: f32 = 2.;
/// A tone next to a loud one is measured by it, but this much less for every step away. So a voice stands out from
/// the tones around it, and still the highs are seen next to the lows.
const SLOPE: f32 = 2.2;
/// Below this tone there are only drums and the bass.
const DRUMS: usize = 11;
/// As in [`Bands`](crate::Bands).
const LEASE: u32 = 80;

/// What is heard, everything from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tones {
    pub tones: [f32; TONES],
    /// How hard a drum was hit just now.
    pub hit: f32,
}
pub struct Scope {
    fft: Fft,
    bins: Vec<Complex>,
    window: Vec<f32>,
    /// Up to here it was looked at.
    last: usize,
    /// The loudest of each tone lately, in dB.
    tops: [f32; TONES],
    /// How loud the drums and the bass were in the last tenths of a second.
    drums: f32,
}
impl Default for Scope {
    fn default() -> Self {
        Self {
            fft: Fft::new(N),
            bins: vec![Complex::new(0., 0.); N],
            window: (0..N).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / N as f32).cos()).collect(),
            last: 0,
            tops: [-30.; TONES],
            drums: 0.,
        }
    }
}
/// Where a tone begins, in Hz.
fn edge(tone: usize) -> f32 {
    LOWEST * (HIGHEST / LOWEST).powf(tone as f32 / TONES as f32)
}
impl Scope {
    /// What is heard at `now`. Nothing if no sound came since it was asked last, as in a pause.
    pub fn read(&mut self, eq: &EqShared, now: Instant) -> Option<Tones> {
        let (tap, rate) = (&eq.tap, eq.sample_rate().max(8000) as f32);
        let kept = tap.lease.swap(LEASE, Ordering::Relaxed) > 0;
        let head = tap.head.load(Ordering::Acquire);
        let ear = tap.heard(head, now, rate);
        let since = ear.wrapping_sub(self.last);
        // Nobody kept the sound until now, so what is there may be from long ago.
        if !kept || since == 0 || since > usize::MAX / 2 {
            if !kept {
                self.last = ear
            }
            return None;
        }
        self.last = ear;
        // The middle of the window is what is heard, if the output has taken that much already.
        let end = (ear + N / 2).min(head);
        if head.wrapping_sub(end) + N * 2 > CAP {
            return None;
        }
        for i in 0..N {
            let (l, r) = tap.frame(end.wrapping_sub(N).wrapping_add(i));
            self.bins[i] = Complex::new(l, r).scale(self.window[i])
        }
        self.fft.fft_inplace(&mut self.bins);
        let power = |k: usize| {
            let at = |k: usize| self.bins[k].re.powi(2) + self.bins[k].im.powi(2);
            at(k) + at(N - k)
        };
        let per = rate / N as f32;
        let db: [f32; TONES] = std::array::from_fn(|t| {
            let (from, to) = (edge(t) / per, edge(t + 1) / per);
            let bins = (from.ceil() as usize).clamp(1, N / 2 - 1)..(to.ceil() as usize).clamp(1, N / 2);
            let p = if bins.is_empty() {
                // The lowest tones are closer to each other than the bins.
                let mid = ((from + to) * 0.5).clamp(1., (N / 2 - 2) as f32);
                let (k, part) = (mid as usize, mid.fract());
                power(k) * (1. - part) + power(k + 1) * part
            } else {
                bins.map(power).fold(0., f32::max)
            };
            10. * (p * 4. / (N * N) as f32).max(1e-12).log10()
        });
        let quiet = FORGETS * since as f32 / rate;
        for (top, db) in self.tops.iter_mut().zip(db) {
            *top = db.max(*top - quiet)
        }
        let mut full = self.tops;
        for t in 1..TONES {
            full[t] = full[t].max(full[t - 1] - SLOPE)
        }
        for t in (1..TONES).rev() {
            full[t - 1] = full[t - 1].max(full[t] - SLOPE)
        }
        let tones: [f32; TONES] = std::array::from_fn(|t| ((db[t] - full[t].max(LEAST) + RANGE) / RANGE).clamp(0., 1.).powf(CURVE));
        let drums = tones[..DRUMS].iter().sum::<f32>() / DRUMS as f32;
        let hit = ((drums - self.drums) * 3. - 0.15).clamp(0., 1.);
        self.drums += (drums - self.drums) * (1. - (-(since as f32) / rate / 0.12).exp());
        Some(Tones { tones, hit })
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
    fn a_tone_stands_where_it_belongs() {
        for hz in [50f32, 110., 440., 1500., 6000., 12000.] {
            let (eq, mut scope) = (EqShared::new(), Scope::default());
            let now = Instant::now();
            assert_eq!(scope.read(&eq, now), None, "nobody asked for it before");
            tone(&eq, hz, 0.4, 9000);
            let all = scope.read(&eq, now).expect("a sound").tones;
            let loudest = (0..TONES).max_by(|a, b| all[*a].total_cmp(&all[*b])).unwrap();
            let there = ((hz / LOWEST).ln() / (HIGHEST / LOWEST).ln() * TONES as f32) as usize;
            assert!(loudest.abs_diff(there) <= 2 && all[loudest] > 0.95, "{hz} Hz is at {loudest} instead of {there}");
            assert!(all.iter().filter(|v| **v > 0.3).count() < 14, "{hz} Hz: {all:?}");
            assert_eq!(scope.read(&eq, now), None, "a pause has nothing new");
            tone(&eq, hz, 0., 9000);
            let all = scope.read(&eq, now).expect("silence is a sound, too").tones;
            assert!(all.iter().all(|v| *v == 0.), "{all:?}")
        }
    }
    #[test]
    fn a_drum_is_hit_once() {
        let (eq, mut scope) = (EqShared::new(), Scope::default());
        let now = Instant::now();
        scope.read(&eq, now);
        // A drum twice a second, seen sixty times a second.
        let mut hits = Vec::new();
        for frame in 0..180usize {
            for i in 0..800 {
                let t = (frame * 800 + i) as f32 / RATE;
                let x = (t * 70. * std::f32::consts::TAU).sin() * (-(t % 0.5) * 16.).exp() * 0.6;
                eq.tap.push(&[x, x])
            }
            hits.push(scope.read(&eq, now).expect("a sound").hit)
        }
        let begins = hits.windows(2).skip(20).filter(|h| h[0] < 0.3 && h[1] >= 0.3).count();
        assert_eq!(begins, 5, "{hits:.1?}")
    }
    #[test]
    fn it_shows_what_reaches_the_ear() {
        let (eq, mut scope) = (EqShared::new(), Scope::default());
        let now = Instant::now();
        scope.read(&eq, now);
        // As with headphones on Bluetooth.
        eq.tap.starts(now + Duration::from_millis(200));
        tone(&eq, 80., 0.5, 14400);
        assert_eq!(scope.read(&eq, now + Duration::from_millis(100)), None);
        assert!(scope.read(&eq, now + Duration::from_millis(300)).expect("it is there").tones[6..12].iter().any(|t| *t > 0.8))
    }
}
