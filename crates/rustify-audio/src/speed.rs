//! A song that goes slower or faster than it was recorded.

/// What becomes of the pitch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Way {
    /// It moves along, as on a record that turns slower.
    #[default]
    Record,
    /// It stays, for everything that sounds at once.
    Music,
    /// It stays, for one voice.
    Speech,
}

/// Frames to both sides that a frame between them is made of.
pub(crate) const SIDE: usize = 12;
/// Places between two frames that are worked out. What lies between those is close to a straight line.
const STEPS: usize = 256;

/// Finds what lies between the frames of a song. A straight line from one to the next takes the brightness out of
/// music, and a song that goes by faster has tones no output can play, which would come back as others.
pub(crate) struct Between {
    taps: Vec<[f32; 2 * SIDE]>,
}
impl Between {
    /// `step` is how many frames of the song go by in one of the output.
    pub(crate) fn new(step: f64) -> Self {
        let cut = (1. / step.max(1e-3)).min(1.) * 0.96;
        let bessel = |x: f64| {
            let (mut sum, mut term, mut k) = (1., 1., 1.);
            while term > sum * 1e-9 {
                term *= (x / (2. * k)) * (x / (2. * k));
                sum += term;
                k += 1.
            }
            sum
        };
        let taps = (0..=STEPS)
            .map(|n| {
                let part = n as f64 / STEPS as f64;
                let mut row = [0f32; 2 * SIDE];
                for (k, tap) in row.iter_mut().enumerate() {
                    // How far this frame is from the place that is asked for.
                    let x = k as f64 - (SIDE - 1) as f64 - part;
                    let turn = std::f64::consts::PI * x * cut;
                    let wave = if turn.abs() < 1e-9 { 1. } else { turn.sin() / turn };
                    let near = 1. - (x / SIDE as f64) * (x / SIDE as f64);
                    *tap = (wave * bessel(7.5 * near.max(0.).sqrt())) as f32
                }
                // As loud as before, wherever the place is.
                let sum: f32 = row.iter().sum();
                row.map(|t| t / sum)
            })
            .collect();
        Self { taps }
    }
    /// The channel `c` of `song`, `part` of the way from frame `at` to the next one.
    #[inline]
    pub(crate) fn at(&self, song: &[f32], channels: usize, c: usize, at: usize, part: f32) -> f32 {
        let place = part * STEPS as f32;
        let n = (place as usize).min(STEPS - 1);
        let rest = place - n as f32;
        let (a, b) = (&self.taps[n], &self.taps[n + 1]);
        let first = at as isize - (SIDE as isize - 1);
        let mut sum = 0.;
        for k in 0..2 * SIDE {
            // Around the song there is silence.
            let x = usize::try_from(first + k as isize).ok().and_then(|f| song.get(f * channels + c)).copied().unwrap_or(0.);
            sum += x * (a[k] + (b[k] - a[k]) * rest)
        }
        sum
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 44_100.;

    /// A tone that goes by at `step`, and how loud another one is in what comes out.
    fn through(hz: f64, step: f64, heard: f64) -> f32 {
        let song: Vec<f32> = (0..RATE as usize).map(|n| (n as f64 * std::f64::consts::TAU * hz / RATE).sin() as f32).collect();
        let between = Between::new(step);
        let out = (0..16_384).map(|n| {
            let at = 100. + n as f64 * step;
            between.at(&song, 1, 0, at as usize, at.fract() as f32)
        });
        let (re, im) = out.enumerate().fold((0f64, 0f64), |(re, im), (n, x)| {
            let (sin, cos) = (n as f64 * std::f64::consts::TAU * heard / RATE).sin_cos();
            let soft = 1. - (n as f64 * std::f64::consts::TAU / 16_384.).cos();
            (re + x as f64 * cos * soft, im + x as f64 * sin * soft)
        });
        (re.hypot(im) * 2. / 16_384.) as f32
    }
    #[test]
    fn a_song_keeps_its_brightness_at_every_speed() {
        for step in [0.5, 0.8, 1.25, 1.5] {
            for hz in [200., 3_000., 9_000., 12_000.] {
                let loud = through(hz, step, hz * step);
                // The very highest tones may get a little softer.
                let less = if hz * step > 16_000. { 0.12 } else { 0.03 };
                assert!((loud - 1.).abs() < less, "{hz} Hz at {step}: {loud}");
            }
        }
        // What would be too high to be heard does not come back as another tone.
        let back = through(19_000., 1.5, RATE - 19_000. * 1.5);
        assert!(back < 0.01, "{back}");
    }
    #[test]
    fn it_begins_and_ends_in_silence() {
        let between = Between::new(1.);
        assert_eq!(between.at(&[], 2, 1, 5, 0.3), 0.);
        assert!((between.at(&[0.5; 400], 2, 1, 100, 0.3) - 0.5).abs() < 1e-3);
        assert!(between.at(&[0.5; 40], 2, 0, 90, 0.).abs() < 1e-6);
    }
}
