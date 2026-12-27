//! Music from the next room. One number moves it away: a wall takes the highs, both sides come together, the room
//! answers a little, and all of it gets quieter, the lows less than the rest, as an ear loses them first.
use crate::eq::{Biquad, DelayLine, State};

/// How far away the next room is. The end of the hall is at 1.
const NEXT_ROOM: f32 = 0.5;
/// Lines that feed each other, in ms. No echo of one falls on that of another.
const LINES: [f32; 4] = [29.7, 37.1, 41.1, 47.9];

/// The value on a line through what holds here, in the next room and down the hall.
fn between(d: f32, [here, next, far]: [f32; 3]) -> f32 {
    if d < NEXT_ROOM {
        here + (next - here) * d / NEXT_ROOM
    } else {
        next + (far - next) * (d - NEXT_ROOM) / (1. - NEXT_ROOM)
    }
}
fn db(v: f32) -> f32 {
    10f32.powf(v / 20.)
}

/// What is only multiplied. These go from one to the next with every sample.
#[derive(Clone, Copy, Default)]
struct Gains {
    /// Of the first samples on, so that the first bit of the way has no step.
    mix: f32,
    /// Highs that find a way around the wall.
    leak: f32,
    narrow: f32,
    level: f32,
    echo: f32,
}
impl Gains {
    #[inline]
    fn map(self, o: Self, f: impl Fn(f32, f32) -> f32) -> Self {
        Self { mix: f(self.mix, o.mix), leak: f(self.leak, o.leak), narrow: f(self.narrow, o.narrow), level: f(self.level, o.level), echo: f(self.echo, o.echo) }
    }
}
#[derive(Clone, Copy, Default)]
struct Way {
    wall: [Biquad; 2],
    lows: Biquad,
    /// What is left after one round of each line.
    keep: [f32; 4],
}

pub(crate) struct Room {
    rate: f32,
    now: f32,
    wanted: f32,
    way: Way,
    gains: Gains,
    to: Gains,
    each: Gains,
    sides: Vec<[State; 3]>,
    lines: [DelayLine; 4],
    soft: [f32; 4],
    tick: u8,
    step: f32,
}
impl Room {
    pub(crate) fn new(rate: f32, channels: usize) -> Self {
        Self {
            rate,
            now: 0.,
            wanted: 0.,
            way: Way::default(),
            gains: Gains::default(),
            to: Gains::default(),
            each: Gains::default(),
            sides: vec![Default::default(); channels.max(1)],
            lines: LINES.map(|ms| DelayLine::new((rate * ms / 1000.) as usize + 4)),
            soft: [0.; 4],
            tick: 0,
            step: 1. - (-32. / (0.11 * rate)).exp(),
        }
    }
    /// From 0, which changes nothing, to 1. It glides there.
    pub(crate) fn go(&mut self, distance: f32) {
        self.wanted = distance
    }
    pub(crate) fn on_the_way(&self) -> bool {
        self.now != self.wanted
    }
    pub(crate) fn is_here(&self) -> bool {
        self.now == 0. && self.wanted == 0. && self.gains.mix == 0.
    }
    /// Where it is right now, for an output that starts.
    pub(crate) fn begin_at(&mut self, distance: f32) {
        (self.now, self.wanted) = (distance, distance);
        self.follow();
        (self.gains, self.each) = (self.to, Gains::default())
    }
    fn follow(&mut self) {
        let (d, fs) = (self.now, self.rate);
        let cut = 2f32.powf(between(d, [14_000f32, 1_900., 800.].map(f32::log2)));
        let decay = between(d, [0.35, 0.55, 1.]);
        self.way = Way {
            wall: [0.62, 0.8].map(|q| Biquad::lowpass(fs, cut.min(fs * 0.45), q)),
            lows: Biquad::low_shelf(fs, 170., between(d, [0., 5., 8.])),
            keep: LINES.map(|ms| db(-60. * ms / 1000. / decay)),
        };
        self.to = Gains {
            mix: (d / 0.08).min(1.),
            leak: between(d, [0.3, 0.07, 0.02]),
            narrow: between(d, [0., 0.6, 0.85]),
            level: db(between(d, [0., -9., -16.])),
            echo: between(d, [0., 0.2, 0.42]),
        };
        self.each = self.to.map(self.gains, |to, now| (to - now) / 32.)
    }
    #[inline]
    pub(crate) fn frame(&mut self, frame: &mut [f32]) {
        if self.is_here() {
            return;
        }
        self.tick = (self.tick + 1) & 31;
        if self.tick == 0 {
            (self.gains, self.each) = (self.to, Gains::default());
            if self.now != self.wanted {
                let rest = self.wanted - self.now;
                self.now = if rest.abs() < 0.0005 { self.wanted } else { self.now + rest * self.step };
                self.follow()
            } else if self.gains.mix == 0. {
                // Nothing is left of it, so it starts anew the next time.
                self.sides.fill(Default::default());
                self.lines.iter_mut().for_each(DelayLine::clear);
                self.soft = [0.; 4];
                return;
            }
        }
        self.gains = self.gains.map(self.each, |now, step| now + step);
        let g = self.gains;
        let w = self.way;
        let middle = frame.iter().sum::<f32>() / frame.len() as f32;
        let mut into = 0.;
        // Both wet sides are heard over the dry one from the first bit of the way on.
        for (x, states) in frame.iter_mut().zip(&mut self.sides) {
            let near = *x + (middle - *x) * g.narrow;
            let [a, b, c] = states;
            let through = b.run(w.wall[1], a.run(w.wall[0], near as f64)) as f32;
            let warm = c.run(w.lows, (through + (near - through) * g.leak) as f64) as f32 * g.level;
            into += through;
            *x += (warm - *x) * g.mix
        }
        into /= frame.len() as f32;
        // Four lines that are mixed without gain or loss, each a little duller every time.
        let mut out = [0f32; 4];
        for i in 0..4 {
            let heard = self.lines[i].read(self.rate * LINES[i] / 1000.);
            self.soft[i] += (heard - self.soft[i]) * 0.35;
            if self.soft[i].abs() < 1e-15 {
                self.soft[i] = 0.
            }
            out[i] = self.soft[i] * w.keep[i]
        }
        let half = out.iter().sum::<f32>() * 0.5;
        for i in 0..4 {
            self.lines[i].write(into * 0.5 + out[i] - half)
        }
        let gain = g.echo * g.level * 1.6;
        for (c, x) in frame.iter_mut().enumerate() {
            *x += if c % 2 == 0 { out[0] + out[2] } else { out[1] + out[3] } * gain
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.;
    fn level(d: f32, hz: f32) -> f32 {
        let mut room = Room::new(RATE, 2);
        room.begin_at(d);
        let mut sum = 0.;
        for n in 0..48_000 {
            let x = (n as f32 * hz * std::f32::consts::TAU / RATE).sin() * 0.5;
            let mut frame = [x; 2];
            room.frame(&mut frame);
            if n >= 24_000 {
                sum += frame[0] * frame[0]
            }
        }
        20. * ((sum / 24_000.).sqrt() * std::f32::consts::SQRT_2 / 0.5).log10()
    }
    #[test]
    fn far_away_the_highs_go_and_the_lows_stay() {
        // A single tone meets the echo of the room, which adds or takes a little.
        for (d, lows, mids, highs) in [(0.5, -4., -9., -26.), (1., -8., -17., -45.)] {
            let [a, b, c] = [70., 400., 7000.].map(|hz| level(d, hz));
            assert!((a - lows).abs() < 3.5, "lows at {d}: {a} dB");
            assert!((b - mids).abs() < 5., "voices at {d}: {b} dB");
            assert!(c < highs, "highs at {d}: {c} dB");
            assert!(a > b && b > c, "{a} {b} {c}");
        }
    }
    #[test]
    fn here_no_sample_changes_and_the_way_there_has_no_step() {
        let mut room = Room::new(RATE, 2);
        let tone = |n: usize| [(n as f32 * 0.03).sin() * 0.8, (n as f32 * 0.03 + 1.).sin() * 0.8];
        let (mut last, mut step, mut peak) = (tone(0), 0f32, 0f32);
        for n in 1..300_000 {
            match n {
                20_000 => room.go(1.),
                90_000 => room.go(0.5),
                120_000 => room.go(0.),
                200_000 => room.go(0.2),
                200_500 => room.go(0.),
                _ => (),
            }
            let mut frame = tone(n);
            room.frame(&mut frame);
            for c in 0..2 {
                step = step.max((frame[c] - last[c]).abs());
                peak = peak.max(frame[c].abs())
            }
            if n < 20_000 || (180_000..200_000).contains(&n) || n > 290_000 {
                assert_eq!(frame, tone(n), "{n}")
            }
            last = frame
        }
        assert!(step < 0.027, "{step}, and the tone itself has steps of 0.024");
        assert!(peak <= 0.81, "{peak}: nothing gets louder than it was");
        assert!(room.is_here());
    }
    #[test]
    fn the_room_goes_quiet_and_never_too_loud() {
        for channels in [1, 2, 6] {
            let mut room = Room::new(RATE, channels);
            room.begin_at(1.);
            let (mut seed, mut peak, mut frame) = (7u32, 0f32, vec![0f32; channels]);
            for n in 0..RATE as usize * 6 {
                for x in frame.iter_mut() {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    // Lows as loud as they get, then nothing.
                    let low = (n as f32 * 50. * std::f32::consts::TAU / RATE).sin().signum() * 0.9;
                    *x = if n < RATE as usize { low + (seed as f32 / u32::MAX as f32 - 0.5) * 0.2 } else { 0. }
                }
                room.frame(&mut frame);
                peak = frame.iter().fold(peak, |p, x| p.max(x.abs()))
            }
            assert!(peak < 1., "{channels}: {peak}");
            assert!(frame.iter().all(|x| x.abs() < 1e-6), "{channels}: {frame:?}");
        }
    }
}
