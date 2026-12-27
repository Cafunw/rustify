//! How loud a song is as a whole, measured as in ITU-R BS.1770: an ear hears highs louder than lows, and quiet
//! parts do not count. From that comes how much louder or quieter it is played next to the others.
use crate::eq::{Biquad, State};
use crate::local::{tagged_loudness, StreamDecoder};
use std::path::Path;

/// What every song is brought to, in LUFS. Spotify and most others use the same.
pub const TARGET: f32 = -14.;
/// Louder is a song only made as far as its peaks stay below this, in dB. The limiter then has nothing to do.
const ROOM: f32 = -1.;
/// No recording is further away than that. A file with a wrong tag must not become a danger to the ears.
const MOST: f32 = 12.;
const LEAST: f32 = -24.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Loudness {
    /// In LUFS, which is a negative number.
    pub lufs: f32,
    /// The highest peak in dB below full scale. Lossy songs may go over it.
    pub peak: f32,
}
impl Loudness {
    /// `None` for numbers no song has.
    pub fn new(lufs: f32, peak: f32) -> Option<Self> {
        ((-70. ..=5.).contains(&lufs) && (-70. ..=20.).contains(&peak)).then_some(Self { lufs, peak })
    }
    /// By how many dB it has to be louder.
    pub fn gain_db(self) -> f32 {
        let gain = TARGET - self.lufs;
        if gain > 0. { gain.min((ROOM - self.peak).max(0.)).min(MOST) } else { gain.max(LEAST) }
    }
    /// That of an album, from its songs and how long they are.
    pub fn of_album(songs: &[(Self, u64)]) -> Option<Self> {
        let time: f64 = songs.iter().map(|s| s.1 as f64).sum();
        let power: f64 = songs.iter().map(|s| s.1 as f64 * 10f64.powf(s.0.lufs as f64 / 10.)).sum();
        let peak = songs.iter().map(|s| s.0.peak).fold(f32::MIN, f32::max);
        (time > 0.).then(|| Self::new((10. * (power / time).log10()) as f32, peak))?
    }
}

/// The two filters of the standard, for any rate.
fn weighting(rate: u32) -> [Biquad; 2] {
    let rate = rate.max(1000) as f64;
    let (k, q) = ((std::f64::consts::PI * 1681.974450955533 / rate).tan(), 0.7071752369554196);
    let high = 10f64.powf(3.999843853973347 / 20.);
    let band = high.powf(0.4996667741545416);
    let a = 1. + k / q + k * k;
    let shelf = Biquad::new(
        [(high + band * k / q + k * k) / a, 2. * (k * k - high) / a, (high - band * k / q + k * k) / a],
        [2. * (k * k - 1.) / a, (1. - k / q + k * k) / a],
    );
    let (k, q) = ((std::f64::consts::PI * 38.13547087602444 / rate).tan(), 0.5003270373238773);
    let a = 1. + k / q + k * k;
    [shelf, Biquad::new([1., -2., 1.], [2. * (k * k - 1.) / a, (1. - k / q + k * k) / a])]
}
/// How loud a frame is to an ear, over time. One for each signal.
pub(crate) struct Ear {
    filters: [Biquad; 2],
    states: [[State; 2]; 2],
}
impl Ear {
    pub(crate) fn new(rate: u32) -> Self {
        Self { filters: weighting(rate), states: Default::default() }
    }
    /// The power of the next frame. More than two channels are the same ones again.
    #[inline]
    pub(crate) fn hear(&mut self, frame: &[f32]) -> f64 {
        let mut power = 0.;
        for (x, [a, b]) in frame.iter().zip(&mut self.states) {
            let y = b.run(self.filters[1], a.run(self.filters[0], *x as f64));
            power += y * y
        }
        power
    }
}

/// Measures a song from its samples.
pub struct Meter {
    ear: Ear,
    channels: usize,
    /// Frames of a tenth of a second, and what has come of the one that is filled.
    step: usize,
    filled: usize,
    power: f64,
    steps: Vec<f32>,
    peak: f32,
}
impl Meter {
    pub fn new(rate: u32, channels: usize) -> Self {
        Self { ear: Ear::new(rate), channels: channels.max(1), step: (rate as usize / 10).max(1), filled: 0, power: 0., steps: Vec::new(), peak: 0. }
    }
    pub fn add(&mut self, samples: &[f32]) {
        for frame in samples.chunks_exact(self.channels) {
            for x in frame {
                self.peak = self.peak.max(x.abs())
            }
            // One channel comes out of both speakers.
            self.power += self.ear.hear(frame) * if self.channels == 1 { 2. } else { 1. };
            self.filled += 1;
            if self.filled == self.step {
                self.steps.push((self.power / self.step as f64) as f32);
                (self.filled, self.power) = (0, 0.)
            }
        }
    }
    /// `None` for silence, and for less than a moment of sound.
    pub fn finish(&self) -> Option<Loudness> {
        let lufs = |power: f64| -0.691 + 10. * power.max(1e-12).log10();
        let blocks: Vec<f64> = self.steps.windows(4).map(|w| w.iter().map(|p| *p as f64).sum::<f64>() / 4.).collect();
        let mean = |least: f64| {
            let (sum, count) = blocks.iter().filter(|p| lufs(**p) > least).fold((0., 0), |(sum, n), p| (sum + p, n + 1));
            (count > 0).then(|| sum / count as f64)
        };
        // What is much quieter than the rest is a pause, or the end that fades out.
        let all = mean(-70.)?;
        let loud = mean(lufs(all) - 10.)?;
        Loudness::new(lufs(loud) as f32, 20. * self.peak.max(1e-6).log10())
    }
}

/// Decodes a song to its end to measure it. Takes about a second, and stops early when `wanted` says so.
pub fn measure(mut song: StreamDecoder, wanted: impl Fn() -> bool) -> Option<Loudness> {
    let mut meter = Meter::new(song.rate, song.channels);
    loop {
        meter.add(song.samples());
        match song.advance() {
            Ok(true) if wanted() => (),
            Ok(false) => return meter.finish(),
            // Half of a song says little about it.
            _ => return None,
        }
    }
}
/// What the tags of a file say about the song and about its album.
pub fn tagged(path: &Path) -> [Option<Loudness>; 2] {
    tagged_loudness(path).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, channels: usize, hz: f32, level: f32, secs: f32) -> Vec<f32> {
        (0..(rate as f32 * secs) as usize)
            .flat_map(|n| std::iter::repeat_n((n as f32 * hz * std::f32::consts::TAU / rate as f32).sin() * level, channels))
            .collect()
    }
    fn heard(rate: u32, channels: usize, parts: &[Vec<f32>]) -> Loudness {
        let mut m = Meter::new(rate, channels);
        parts.iter().for_each(|p| m.add(p));
        m.finish().unwrap()
    }
    #[test]
    fn a_tone_measures_what_the_standard_says() {
        // 1 kHz at -23 dBFS in both channels is -23 LUFS, in every rate.
        let level = 10f32.powf(-23. / 20.);
        for rate in [44_100, 48_000, 96_000] {
            let l = heard(rate, 2, &[tone(rate, 2, 1000., level, 5.)]);
            assert!((l.lufs + 23.).abs() < 0.1 && (l.peak + 23.).abs() < 0.1, "{rate}: {l:?}");
            let one = heard(rate, 1, &[tone(rate, 1, 1000., level, 5.)]);
            assert!((one.lufs - l.lufs).abs() < 0.1, "{one:?}");
        }
        assert!(heard(48_000, 2, &[tone(48_000, 2, 40., level, 5.)]).lufs < -25., "lows are heard less");
    }
    #[test]
    fn pauses_do_not_make_a_song_quieter() {
        let loud = tone(48_000, 2, 1000., 0.2, 6.);
        let (a, b) = (heard(48_000, 2, &[loud.clone()]), heard(48_000, 2, &[tone(48_000, 2, 1000., 0.002, 20.), loud, vec![0.; 48_000 * 20]]));
        assert!((a.lufs - b.lufs).abs() < 0.4, "{a:?} {b:?}");
        assert_eq!(Meter::new(48_000, 2).finish(), None);
        let mut silent = Meter::new(48_000, 2);
        silent.add(&vec![0.; 96_000 * 3]);
        assert_eq!(silent.finish(), None);
    }
    #[test]
    fn the_gain_leaves_room_for_the_peaks() {
        let gain = |lufs, peak| Loudness::new(lufs, peak).unwrap().gain_db();
        assert_eq!(gain(-8., 0.5), -6.);
        assert_eq!(gain(-20., -10.), 6.);
        assert_eq!(gain(-20., -3.), 2., "only as far as its peaks allow");
        assert_eq!(gain(-20., 0.), 0.);
        assert_eq!(gain(-40., -30.), 12.);
        assert_eq!(gain(-60., -58.), 12.);
        assert!([Loudness::new(f32::NAN, 0.), Loudness::new(-14., f32::INFINITY), Loudness::new(-200., 0.), Loudness::new(40., 0.)].iter().all(Option::is_none));
    }
    #[test]
    fn an_album_is_as_loud_as_its_songs_together() {
        let song = |lufs, peak| Loudness { lufs, peak };
        let l = Loudness::of_album(&[(song(-10., -1.), 200), (song(-10., -3.), 100)]).unwrap();
        assert!((l.lufs + 10.).abs() < 0.01 && l.peak == -1.);
        let l = Loudness::of_album(&[(song(-10., -1.), 100), (song(-30., -9.), 100)]).unwrap();
        assert!((l.lufs + 12.97).abs() < 0.05, "{l:?}");
        assert_eq!(Loudness::of_album(&[]), None);
    }
}
