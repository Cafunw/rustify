//! For as long as a hand holds it: the song without any change, just as loud as with them, or only a part of it.
use crate::eq::{Biquad, State};
use crate::loudness::Ear;
use std::sync::atomic::{AtomicU32, Ordering};

/// What is to be heard.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Listen {
    #[default]
    All,
    /// The song as it is in the file.
    Plain,
    /// What is around this frequency.
    Part(f32),
}

/// It has to be asked for again and again. Should the window vanish with the button down, the sound comes back.
#[derive(Debug, Default)]
pub(crate) struct Ask {
    /// 0 for all, -1 for the plain song, or a frequency.
    what: AtomicU32,
    beat: AtomicU32,
}
impl Ask {
    pub(crate) fn ask(&self, what: Listen) {
        let v = match what {
            Listen::All => 0.,
            Listen::Plain => -1.,
            Listen::Part(hz) => if hz.is_finite() { hz.clamp(20., 20_000.) } else { 0. },
        };
        self.what.store(v.to_bits(), Ordering::Relaxed);
        self.beat.fetch_add(1, Ordering::Release);
    }
    fn read(&self) -> (Listen, u32) {
        let beat = self.beat.load(Ordering::Acquire);
        let v = f32::from_bits(self.what.load(Ordering::Relaxed));
        (if v == 0. { Listen::All } else if v < 0. { Listen::Plain } else { Listen::Part(v) }, beat)
    }
}

/// Seconds without a word after which the whole music is back.
const LEASE: f32 = 0.8;
/// After this many of them nobody looks at it any more, and the loudness is not measured.
const LOOKED_AT: f32 = 20.;
/// The loudness is that of the last seconds.
const HEARD: f32 = 3.;
const BLOCK: u32 = 512;
/// A part of the music is quieter than all of it, so it may be a little louder than it was in there.
const LOUDER: f32 = 1.5;

pub(crate) struct Compare {
    rate: f32,
    beat: u32,
    wanted: Listen,
    /// Samples until nobody has asked for too long, and until nobody looks.
    lease: u32,
    looked: u32,
    plain: f32,
    part: f32,
    ramp: f32,
    dry: Vec<f32>,
    ears: [Ear; 2],
    /// Of the block that is filled, and of the last seconds.
    power: [f64; 2],
    mean: [f64; 2],
    filled: u32,
    blocks: f64,
    gain: f32,
    gain_to: f32,
    /// As powers of two.
    pitch: f32,
    pitch_to: f32,
    band: [Biquad; 2],
    states: Vec<[State; 2]>,
    tick: u8,
}
impl Compare {
    pub(crate) fn new(rate: f32, channels: usize) -> Self {
        let channels = channels.max(1);
        Self {
            rate,
            beat: 0,
            wanted: Listen::All,
            lease: 0,
            looked: 0,
            plain: 0.,
            part: 0.,
            ramp: 1. / (0.015 * rate),
            dry: vec![0.; channels],
            ears: [Ear::new(rate as u32), Ear::new(rate as u32)],
            power: [0.; 2],
            mean: [0.; 2],
            filled: 0,
            blocks: 0.,
            gain: 1.,
            gain_to: 1.,
            pitch: 10.,
            pitch_to: 10.,
            band: [Biquad::default(); 2],
            states: vec![Default::default(); channels],
            tick: 0,
        }
    }
    pub(crate) fn follow(&mut self, ask: &Ask) {
        let (what, beat) = ask.read();
        if beat != self.beat {
            self.beat = beat;
            self.looked = (self.rate * LOOKED_AT) as u32;
            self.lease = if what == Listen::All { 0 } else { (self.rate * LEASE) as u32 };
            if let Listen::Part(hz) = what {
                self.pitch_to = hz.log2();
                if self.part == 0. {
                    self.pitch = self.pitch_to;
                    self.states.fill(Default::default());
                    self.tune()
                }
            }
            self.wanted = what
        }
        if self.lease == 0 {
            self.wanted = Listen::All
        }
    }
    /// Something about the sound was changed, so what was measured is not true any more.
    pub(crate) fn changed(&mut self) {
        self.blocks = 0.
    }
    pub(crate) fn is_on(&self) -> bool {
        self.looked > 0 || self.plain > 0. || self.part > 0.
    }
    /// How a frame comes in, before anything is done to it.
    #[inline]
    pub(crate) fn keep(&mut self, frame: &[f32]) {
        for (d, x) in self.dry.iter_mut().zip(frame) {
            *d = if x.is_finite() { *x } else { 0. }
        }
    }
    fn tune(&mut self) {
        // About an octave and a half to both sides, and then it falls quickly.
        let hz = self.pitch.exp2();
        self.band = [Biquad::highpass(self.rate, hz * 0.62, 0.8), Biquad::lowpass(self.rate, (hz * 1.62).min(self.rate * 0.45), 0.8)]
    }
    fn weigh(&mut self) {
        let [dry, wet] = std::mem::take(&mut self.power).map(|p| p / BLOCK as f64);
        self.filled = 0;
        // Silence tells nothing. While the plain song is heard it keeps its loudness, once that is known.
        let most = (HEARD * self.rate / BLOCK as f32) as f64;
        if dry < 1e-9 || self.plain > 0. && self.blocks * 2. > most {
            return;
        }
        self.blocks = (self.blocks + 1.).min(most);
        for (mean, now) in self.mean.iter_mut().zip([dry, wet]) {
            *mean += (now - *mean) / self.blocks
        }
        // A tenth of a second is no loudness yet.
        if self.blocks * BLOCK as f64 >= self.rate as f64 * 0.1 {
            self.gain_to = ((self.mean[1] / self.mean[0]).sqrt() as f32).clamp(0.06, 4.)
        }
    }
    /// What is heard instead of `frame`, which has all changes in it.
    #[inline]
    pub(crate) fn frame(&mut self, frame: &mut [f32]) {
        self.looked = self.looked.saturating_sub(1);
        self.lease = self.lease.saturating_sub(1);
        self.power[0] += self.ears[0].hear(&self.dry);
        self.power[1] += self.ears[1].hear(frame);
        self.filled += 1;
        if self.filled >= BLOCK {
            self.weigh()
        }
        let step = |now: f32, on: bool| if on { (now + self.ramp).min(1.) } else { (now - self.ramp).max(0.) };
        self.plain = step(self.plain, self.wanted == Listen::Plain);
        self.part = step(self.part, matches!(self.wanted, Listen::Part(_)));
        // Nobody hears it at first, so it may be there at once.
        self.gain = if self.plain <= self.ramp { self.gain_to } else { self.gain + (self.gain_to - self.gain) * self.ramp * 0.2 };
        if self.part > 0. {
            self.tick = (self.tick + 1) & 31;
            if self.tick == 0 && self.pitch != self.pitch_to {
                let rest = self.pitch_to - self.pitch;
                self.pitch = if rest.abs() < 0.001 { self.pitch_to } else { self.pitch + rest * (32. * self.ramp * 0.6).min(1.) };
                self.tune()
            }
            for (x, [a, b]) in frame.iter_mut().zip(&mut self.states) {
                let only = b.run(self.band[1], a.run(self.band[0], *x as f64)) as f32 * LOUDER;
                *x += (only - *x) * self.part
            }
        }
        if self.plain > 0. {
            for (x, dry) in frame.iter_mut().zip(&self.dry) {
                *x += (dry * self.gain - *x) * self.plain
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eq::{EqConfig, EqRuntime, EqShared};
    use crate::loudness::Meter;
    use std::sync::Arc;

    const RATE: usize = 48_000;
    /// Something with all frequencies in it that never says the same twice.
    struct Noise(u32, f32);
    impl Noise {
        fn next(&mut self) -> f32 {
            self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            self.1 += ((self.0 as f32 / u32::MAX as f32 - 0.5) - self.1) * 0.35;
            self.1 * 0.7
        }
    }
    fn runtime(gains: [f32; 6]) -> (Arc<EqShared>, EqRuntime) {
        let eq = Arc::new(EqShared::new());
        eq.configure(EqConfig::basic(true, gains));
        let rt = EqRuntime::new(eq.clone(), RATE as f32, 2);
        (eq, rt)
    }
    fn loudness(samples: &[f32]) -> f32 {
        let mut m = Meter::new(RATE as u32, 1);
        m.add(samples);
        m.finish().unwrap().lufs
    }

    #[test]
    fn the_plain_song_is_as_loud_as_the_changed_one() {
        for gains in [[6., 5., 2., 0., 0., 0.], [-6., -4., 0., 3., 6., 6.], [-6.; 6]] {
            let (eq, mut rt) = runtime(gains);
            eq.set_distance(0.4);
            let (mut noise, mut song, mut heard) = (Noise(3, 0.), Vec::new(), Vec::new());
            for n in 0..RATE * 9 {
                if n % 480 == 0 {
                    eq.listen(if n < RATE * 6 { Listen::All } else { Listen::Plain });
                    rt.begin_buffer()
                }
                let x = noise.next();
                let mut frame = [x; 2];
                rt.frame(&mut frame, 1.);
                song.push(x);
                heard.push(frame[0])
            }
            let (changed, plain) = (loudness(&heard[RATE * 2..RATE * 6]), loudness(&heard[RATE * 6 + 2000..]));
            assert!((changed - plain).abs() < 0.4, "{gains:?}: {changed} and {plain}");
            // Louder or quieter is all it is, and that stays the same while it is held.
            let gain = heard[RATE * 7] / song[RATE * 7];
            for n in RATE * 6 + 4000..RATE * 9 {
                assert!((heard[n] - song[n] * gain).abs() < 1e-4, "{gains:?} at {n}")
            }
        }
    }
    #[test]
    fn a_part_is_all_that_is_left() {
        let level = |part: f32, hz: f32| {
            let (eq, mut rt) = runtime([0.; 6]);
            let mut sum = 0.;
            for n in 0..RATE {
                if n % 480 == 0 {
                    eq.listen(Listen::Part(part));
                    rt.begin_buffer()
                }
                let mut frame = [(n as f32 * hz * std::f32::consts::TAU / RATE as f32).sin() * 0.3; 2];
                rt.frame(&mut frame, 1.);
                if n > RATE / 2 {
                    sum += frame[1] * frame[1]
                }
            }
            10. * (sum / (RATE / 2) as f32 / 0.045).log10()
        };
        for part in [60., 400., 2400., 9600.] {
            assert!((0. ..4.).contains(&level(part, part)), "{part}: {}", level(part, part));
            for off in [part / 8., part * 8.] {
                assert!(off > RATE as f32 * 0.4 || level(part, off) < -20., "{off} in {part}: {}", level(part, off))
            }
        }
    }
    #[test]
    fn nothing_clicks_and_nobody_is_left_with_it() {
        let (eq, mut rt) = runtime([6., 6., 3., 0., -3., -6.]);
        let tone = |n: usize| (n as f32 * 0.02).sin() * 0.4;
        let (mut last, mut usual, mut most, mut end) = (0f32, 0f32, 0f32, 0.);
        for n in 0..RATE * 8 {
            let what = match n * 10 / RATE {
                20..=29 => Listen::Plain,
                40..=44 => Listen::Part(150.),
                45..=47 => Listen::Part(6000.),
                48..=49 => Listen::Part(60.),
                _ => Listen::All,
            };
            // From here on nobody says a word.
            if n % 480 == 0 {
                if n < RATE * 6 {
                    eq.listen(what)
                } else if n == RATE * 6 {
                    eq.listen(Listen::Part(9000.))
                }
                rt.begin_buffer()
            }
            let mut frame = [tone(n); 2];
            rt.frame(&mut frame, 1.);
            let step = (frame[0] - last).abs();
            if (RATE..RATE * 2).contains(&n) {
                usual = usual.max(step)
            } else if n > RATE * 2 {
                most = most.max(step)
            }
            if n > RATE * 7 {
                end = frame[0].abs().max(end)
            }
            assert!(frame[0].abs() <= 1.);
            last = frame[0]
        }
        assert!(most < usual * 2.2, "{most} after {usual}");
        assert!(end > 0.2, "the whole music is back by itself: {end}");
    }
    #[test]
    fn without_a_change_nothing_changes() {
        let eq = Arc::new(EqShared::new());
        let mut rt = EqRuntime::new(eq.clone(), RATE as f32, 2);
        let mut noise = Noise(9, 0.);
        for n in 0..RATE * 2 {
            if n % 480 == 0 {
                eq.listen(if n > RATE { Listen::Plain } else { Listen::All });
                rt.begin_buffer()
            }
            let x = noise.next();
            let mut frame = [x, -x];
            rt.frame(&mut frame, 1.);
            assert!((frame[0] - x).abs() < 1e-6 && (frame[1] + x).abs() < 1e-6, "{n}")
        }
    }
}
