//! Turns down what sits in the middle between left and right, which in most songs is the voice.
//!
//! In every part of the spectrum the middle is chosen so that what remains of both sides has nothing in common any
//! more. Bass and kick are in the middle too, so the lowest tones stay, and so do the highest, where the cymbals
//! are. A snare or a solo in the middle goes with the voice: nothing here knows what a voice is.
use crate::pitch::window;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use symphonia::core::dsp::{complex::Complex, fft::Fft};

/// From one frame to the next. Four of them overlap.
const HOP_SECS: f32 = 0.023;
const OVERLAP: usize = 4;
const ZERO: Complex = Complex { re: 0., im: 0. };
/// Below the first nothing is taken, above the second everything, and the other way around at the top.
const LOW: [f32; 2] = [110., 190.];
const HIGH: [f32; 2] = [10_000., 16_000.];
/// Quieter than this next to the middle, the sides are only noise. As power.
const NO_SIDES: f32 = 1e-4;
/// So many frames with sides are not one crackle.
const ENOUGH: u32 = 3;

/// What is known of a song: whether its sides differ.
#[derive(Debug, Default)]
pub(crate) struct Sides(AtomicU8);
impl Sides {
    pub(crate) fn differ(&self) -> bool {
        self.0.load(Ordering::Relaxed) == 2
    }
    /// Everything is in the middle so far, and without it nothing would be left.
    pub(crate) fn are_one(&self) -> bool {
        self.0.load(Ordering::Relaxed) == 1
    }
    pub(crate) fn set(&self, differ: bool) {
        self.0.store(1 + differ as u8, Ordering::Relaxed)
    }
}

pub(crate) struct Voice {
    /// How much is taken away: 0 nothing, 1 all.
    amount: f32,
    /// How much of that is done. It waits until the song has shown that it has sides.
    open: f32,
    sides: Arc<Sides>,
    /// Frames with and without sides.
    seen: [u32; 2],
    block: usize,
    hop: usize,
    fft: Fft,
    window: Vec<f32>,
    /// By bin.
    weight: Vec<f32>,
    middle: Vec<Complex>,
    power: Vec<[f32; 2]>,
    /// Left and right are the two parts of one number, so one transform does both.
    input: Vec<Complex>,
    tail: Vec<Complex>,
    work: Vec<Complex>,
    ready: std::collections::VecDeque<Complex>,
    /// Frames of the output that are still to be left out, until it is in step with the input.
    drop: usize,
    taken: u64,
    given: u64,
    over: bool,
}

fn rises(x: f32, [from, to]: [f32; 2]) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}
fn power(a: Complex) -> f32 {
    a.re * a.re + a.im * a.im
}

impl Voice {
    /// `lead` frames come in first and are not heard.
    pub(crate) fn new(amount: f32, rate: u32, lead: usize, sides: Arc<Sides>) -> Self {
        let hop = ((rate as f32 * HOP_SECS) as usize).max(16);
        let block = hop * OVERLAP;
        let size = block.next_power_of_two();
        let hz = rate.max(1) as f32 / size as f32;
        Self {
            amount: amount.clamp(0., 1.),
            open: sides.differ() as u8 as f32,
            sides,
            seen: [0; 2],
            block,
            hop,
            fft: Fft::new(size),
            window: window(block, hop),
            weight: (0..size / 2).map(|b| rises(b as f32 * hz, LOW) * (1. - rises(b as f32 * hz, HIGH))).collect(),
            middle: vec![ZERO; size / 2],
            power: vec![[0.; 2]; size / 2],
            input: vec![ZERO; block - hop],
            tail: vec![ZERO; block],
            work: vec![ZERO; size],
            ready: Default::default(),
            drop: block - hop + lead,
            taken: 0,
            given: 0,
            over: false,
        }
    }
    /// How many frames are best to come in first.
    pub(crate) fn lead(rate: u32) -> u64 {
        (rate as f32 * HOP_SECS * OVERLAP as f32) as u64
    }
    /// Frames that wait to be read.
    pub(crate) fn ready(&self) -> usize {
        self.ready.len()
    }
    /// Takes what comes next in `channels` interleaved, of which the first two are left and right.
    pub(crate) fn write(&mut self, samples: &[f32], channels: usize) {
        for frame in samples.chunks_exact(channels) {
            self.push(Complex::new(frame[0], frame[1]))
        }
    }
    /// Writes up to `most` samples to `out`, in as many channels as it was given.
    pub(crate) fn read(&mut self, out: &mut Vec<f32>, most: usize, channels: usize) {
        for frame in self.ready.drain(..(most / channels).min(self.ready.len())) {
            out.extend((0..channels).map(|c| if c % 2 == 1 { frame.im } else { frame.re }))
        }
    }
    /// The song is over: lets out what is still inside, and not a frame more than came in.
    pub(crate) fn finish(&mut self) {
        if std::mem::replace(&mut self.over, true) {
            return;
        }
        let end = self.taken + (self.block - self.hop) as u64;
        while self.given < end {
            self.push(ZERO)
        }
        self.ready.truncate(self.ready.len().saturating_sub((self.given - end) as usize))
    }

    fn push(&mut self, frame: Complex) {
        self.taken += 1;
        self.input.push(frame);
        if self.input.len() < self.block {
            return;
        }
        self.frame();
        self.input.drain(..self.hop);
        let skipped = self.drop.min(self.hop);
        self.drop -= skipped;
        self.given += self.hop as u64;
        self.ready.extend(&self.tail[skipped..self.hop]);
        self.tail.copy_within(self.hop.., 0);
        self.tail[self.block - self.hop..].fill(ZERO)
    }

    fn frame(&mut self) {
        let (size, bins) = (self.work.len(), self.work.len() / 2);
        self.work.fill(ZERO);
        for ((to, x), w) in self.work.iter_mut().zip(&self.input).zip(&self.window) {
            *to = *x * *w
        }
        self.fft.fft_inplace(&mut self.work);
        let mut total = [0f32; 2];
        for b in 1..bins {
            // Left is half of the sum of these two, and right is half of the difference, turned back.
            let (x, y) = (self.work[b], self.work[size - b].conj());
            let (left, d) = ((x + y) * 0.5, (x - y) * 0.5);
            let right = Complex::new(d.im, -d.re);
            self.middle[b] = left + right;
            self.power[b] = [power(left + right), power(left - right)];
            total[0] += self.power[b][0];
            total[1] += self.power[b][1]
        }
        self.look(total);
        if self.open > 0. {
            for b in 1..bins - 1 {
                // A little of the bins next to it, so that single ones do not ring.
                let near = |n: usize| self.power[b - 1][n] + 2. * self.power[b][n] + self.power[b + 1][n];
                let (sum, difference) = (near(0), near(1));
                if sum <= difference || self.weight[b] == 0. {
                    continue;
                }
                let share = 0.5 - 0.5 * (difference / sum).sqrt();
                let c = self.middle[b] * (share * self.weight[b] * self.amount * self.open);
                self.work[b] = self.work[b] - Complex::new(c.re - c.im, c.im + c.re);
                self.work[size - b] = self.work[size - b] - Complex::new(c.re + c.im, c.re - c.im)
            }
        }
        self.fft.ifft_inplace(&mut self.work);
        for ((y, x), w) in self.tail.iter_mut().zip(&self.work).zip(&self.window) {
            *y += *x * *w
        }
    }
    /// Without sides the whole song would go, so then nothing is done.
    fn look(&mut self, [middle, side]: [f32; 2]) {
        if !self.sides.differ() && middle + side > 1e-3 {
            let there = side > middle * NO_SIDES;
            self.seen[there as usize] += 1;
            if self.seen[1] >= ENOUGH {
                self.sides.set(true)
            } else if self.seen[0] as usize * self.hop > self.block * 10 {
                self.sides.set(false)
            }
        }
        if self.sides.differ() {
            self.open = (self.open + 0.2).min(1.)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 44_100;
    fn tone(hz: f32, n: usize) -> f32 {
        (n as f64 * hz as f64 * std::f64::consts::TAU / RATE as f64).sin() as f32
    }
    /// A song by its two sides, with `amount` taken away.
    fn sing(amount: f32, frames: usize, song: impl Fn(usize) -> [f32; 2]) -> (Vec<[f32; 2]>, Arc<Sides>) {
        let sides = Arc::new(Sides::default());
        let mut voice = Voice::new(amount, RATE, 0, sides.clone());
        let all: Vec<f32> = (0..frames).flat_map(&song).collect();
        let mut out = Vec::new();
        for part in all.chunks(2 * 777) {
            voice.write(part, 2);
            voice.read(&mut out, 2 * 500, 2)
        }
        voice.finish();
        voice.read(&mut out, usize::MAX, 2);
        assert_eq!(out.len(), all.len(), "as long as it was");
        (out.chunks(2).map(|f| [f[0], f[1]]).collect(), sides)
    }
    /// How loud a tone is on one side, in the middle of what was heard.
    fn level(heard: &[[f32; 2]], side: usize, hz: f32) -> f32 {
        let part = &heard[heard.len() / 2..heard.len() / 2 + RATE as usize / 2];
        let (mut re, mut im) = (0f64, 0f64);
        for (n, f) in part.iter().enumerate() {
            let (sin, cos) = (n as f64 * hz as f64 * std::f64::consts::TAU / RATE as f64).sin_cos();
            re += f[side] as f64 * cos;
            im += f[side] as f64 * sin
        }
        20. * (((re * re + im * im).sqrt() * 2. / part.len() as f64) as f32).max(1e-9).log10()
    }
    /// Bass and voice in the middle, a guitar on the left and keys on the right.
    fn band(n: usize) -> [f32; 2] {
        let middle = 0.2 * tone(60., n) + 0.2 * tone(700., n) + 0.1 * tone(1400., n);
        [middle + 0.1 * tone(440., n), middle + 0.1 * tone(1000., n)]
    }

    #[test]
    fn the_voice_goes_and_the_band_stays() {
        let (before, _) = sing(0., RATE as usize * 3, band);
        let (after, sides) = sing(1., RATE as usize * 3, band);
        assert!(sides.differ());
        let change = |side: usize, hz: f32| level(&after, side, hz) - level(&before, side, hz);
        for side in [0, 1] {
            assert!(change(side, 700.) < -30. && change(side, 1400.) < -30., "{} {}", change(side, 700.), change(side, 1400.));
            assert!(change(side, 60.).abs() < 0.2, "the bass is still there: {}", change(side, 60.));
        }
        assert!(change(0, 440.).abs() < 0.3 && change(1, 1000.).abs() < 0.3, "{} {}", change(0, 440.), change(1, 1000.));
        let (half, _) = sing(0.5, RATE as usize * 3, band);
        let change = level(&half, 0, 700.) - level(&before, 0, 700.);
        assert!((change + 6.).abs() < 0.5, "half of it is 6 dB: {change}");
    }
    #[test]
    fn what_is_on_one_side_only_is_not_touched() {
        let song = |n: usize| [0.3 * tone(300., n) + 0.2 * tone(3000., n), 0.];
        let (heard, _) = sing(1., RATE as usize, song);
        let most = heard.iter().enumerate().map(|(n, f)| (f[0] - song(n)[0]).abs().max(f[1].abs())).fold(0., f32::max);
        assert!(most < 2e-3, "in step and as it was: {most}");
    }
    #[test]
    fn a_song_without_sides_stays_whole() {
        let song = |n: usize| [0.3 * tone(300., n) + 0.2 * tone(3000., n); 2];
        let (heard, sides) = sing(1., RATE as usize * 3, song);
        assert!(sides.are_one());
        let most = heard.iter().enumerate().map(|(n, f)| (f[0] - song(n)[0]).abs()).fold(0., f32::max);
        assert!(most < 2e-3, "{most}");
        let (_, sides) = sing(1., RATE as usize * 2, |_| [0.; 2]);
        assert!(!sides.are_one() && !sides.differ(), "silence tells nothing");
        // A quiet start in the middle, and then the band.
        let (heard, sides) = sing(1., RATE as usize * 6, |n| if n < RATE as usize * 2 { [0.2 * tone(700., n); 2] } else { band(n) });
        assert!(sides.differ() && level(&heard, 0, 700.) < -44.);
    }
}
