//! Where the music is around the head: what headphones leave out, and how much each side gets.
use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};

/// A little of each side goes to the other ear, later and without highs, as from two speakers in a room.
/// The three are those of Bauer's circuit that are used the most.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Crossfeed {
    #[default]
    Off,
    /// As in the amplifiers of Jan Meier.
    Light,
    /// As in those of Chu Moy.
    Medium,
    Strong,
}
impl Crossfeed {
    pub const ALL: [Self; 4] = [Self::Off, Self::Light, Self::Medium, Self::Strong];
    pub fn from_index(n: usize) -> Self {
        Self::ALL.get(n).copied().unwrap_or_default()
    }
    /// Up to which frequency the other ear hears it, and by how many dB less.
    fn cut(self) -> (f64, f64) {
        match self {
            Self::Off | Self::Strong => (700., 4.5),
            Self::Medium => (700., 6.),
            Self::Light => (650., 9.5),
        }
    }
}

/// What the listener has set. The audio thread reads it without waiting for anybody.
#[derive(Debug, Default)]
pub(crate) struct Place {
    crossfeed: AtomicU8,
    balance: AtomicU32,
    distance: AtomicU32,
}
impl Place {
    pub(crate) fn set_crossfeed(&self, c: Crossfeed) {
        self.crossfeed.store(c as u8, Ordering::Relaxed)
    }
    pub(crate) fn crossfeed(&self) -> Crossfeed {
        Crossfeed::from_index(self.crossfeed.load(Ordering::Relaxed) as usize)
    }
    pub(crate) fn set_distance(&self, d: f32) {
        self.distance.store(if d.is_finite() { d.clamp(0., 1.) } else { 0. }.to_bits(), Ordering::Relaxed)
    }
    pub(crate) fn distance(&self) -> f32 {
        f32::from_bits(self.distance.load(Ordering::Relaxed))
    }
    /// From -1, only the left side, to 1, only the right one.
    pub(crate) fn set_balance(&self, b: f32) {
        self.balance.store(if b.is_finite() { b.clamp(-1., 1.) } else { 0. }.to_bits(), Ordering::Relaxed)
    }
    pub(crate) fn balance(&self) -> f32 {
        f32::from_bits(self.balance.load(Ordering::Relaxed))
    }
}

/// Two filters of the first order for each side: what goes to the other ear, and what stays, with less lows by as
/// much as the other side brings. Without crossfeed the first gives nothing and the second what it gets.
#[derive(Clone, Copy, PartialEq)]
struct Cross {
    away: [f64; 2],
    stay: [f64; 3],
    gain: f64,
}
impl Cross {
    fn new(kind: Crossfeed, rate: f64) -> Self {
        let (cut, level) = kind.cut();
        let (low, high) = (level * -5. / 6. - 3., level / 6. - 3.);
        let (away, less) = (10f64.powf(low / 20.), 1. - 10f64.powf(high / 20.));
        let cut_high = cut * 2f64.powf((low - 20. * less.log10()) / 12.);
        let pole = |hz: f64| (-std::f64::consts::TAU * hz / rate).exp();
        let (a, b) = (pole(cut), pole(cut_high));
        if kind == Crossfeed::Off {
            return Self { away: [0., a], stay: [1., -b, b], gain: 1. };
        }
        Self { away: [away * (1. - a), a], stay: [1. - less * (1. - b), -b, b], gain: 1. / (1. - less + away) }
    }
    /// Goes a part of the way to `to`. Nothing clicks, as every filter between two of these is one as well.
    fn towards(&mut self, to: &Self, part: f64) {
        let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
        let values = |c: &Self| [c.away[0], c.away[1], c.stay[0], c.stay[1], c.stay[2], c.gain];
        let (now, then) = (values(self), values(to));
        if now.iter().zip(then).all(|(a, b)| near(*a, b)) {
            *self = *to;
            return;
        }
        let v: [f64; 6] = std::array::from_fn(|i| now[i] + (then[i] - now[i]) * part);
        *self = Self { away: [v[0], v[1]], stay: [v[2], v[3], v[4]], gain: v[5] }
    }
}

/// The part that runs in the output. Only two channels are two ears.
pub(crate) struct Spread {
    rate: f64,
    pub(crate) kind: Crossfeed,
    cross: Cross,
    wanted: Cross,
    /// For each side: what goes away, what stays, and what came last.
    state: [[f64; 3]; 2],
    crossing: bool,
    sides: [f32; 2],
    pub(crate) wanted_sides: [f32; 2],
    tick: u8,
    step: f64,
    glide: f32,
}
impl Spread {
    pub(crate) fn new(place: &Place, rate: f32) -> Self {
        let rate = rate as f64;
        let kind = place.crossfeed();
        let cross = Cross::new(kind, rate);
        let mut out = Self {
            rate,
            kind,
            cross,
            wanted: cross,
            state: [[0.; 3]; 2],
            crossing: kind != Crossfeed::Off,
            sides: [1.; 2],
            wanted_sides: [1.; 2],
            tick: 0,
            step: 1. - (-32. / (0.03 * rate)).exp(),
            glide: 1. - (-1. / (0.02 * rate as f32)).exp(),
        };
        out.follow(place);
        out.sides = out.wanted_sides;
        out
    }
    /// Takes over what was set. Called once for a buffer.
    pub(crate) fn follow(&mut self, place: &Place) {
        let kind = place.crossfeed();
        if kind != self.kind {
            (self.kind, self.wanted) = (kind, Cross::new(kind, self.rate));
            self.crossing = true
        }
        let b = place.balance();
        self.wanted_sides = [(1. - b).min(1.), (1. + b).min(1.)]
    }
    #[inline]
    pub(crate) fn frame(&mut self, frame: &mut [f32]) {
        let [l, r] = frame else { return };
        if self.crossing {
            self.tick = (self.tick + 1) & 31;
            if self.tick == 0 && self.cross != self.wanted {
                self.cross.towards(&self.wanted, self.step);
                if self.kind == Crossfeed::Off && self.cross == self.wanted {
                    self.crossing = false;
                    self.state = [[0.; 3]; 2];
                    return self.weigh(l, r);
                }
            }
            let c = self.cross;
            for (x, [away, stay, last]) in [&*l, &*r].into_iter().zip(&mut self.state) {
                let x = *x as f64;
                *away = c.away[0] * x + c.away[1] * *away;
                *stay = c.stay[0] * x + c.stay[1] * *last + c.stay[2] * *stay;
                *last = x;
                // Silence leaves numbers so small that the CPU takes 25 times as long for them.
                for v in [away, stay] {
                    if v.abs() < 1e-30 {
                        *v = 0.
                    }
                }
            }
            let [a, b] = self.state;
            (*l, *r) = (((a[1] + b[0]) * c.gain) as f32, ((b[1] + a[0]) * c.gain) as f32)
        }
        self.weigh(l, r)
    }
    #[inline]
    fn weigh(&mut self, l: &mut f32, r: &mut f32) {
        if self.sides == self.wanted_sides && self.sides == [1.; 2] {
            return;
        }
        for (side, wanted) in self.sides.iter_mut().zip(self.wanted_sides) {
            let rest = wanted - *side;
            *side = if rest.abs() < 0.0001 { wanted } else { *side + rest * self.glide }
        }
        *l *= self.sides[0];
        *r *= self.sides[1];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.;
    /// How loud both sides are at the end, for a tone that is played on each side with its own level.
    fn heard(spread: &mut Spread, hz: f32, levels: [f32; 2]) -> [f32; 2] {
        let count = 24_000;
        let mut sum = [0f32; 2];
        for n in 0..count {
            let x = (n as f32 * hz * std::f32::consts::TAU / RATE).sin();
            let mut frame = levels.map(|l| x * l);
            spread.frame(&mut frame);
            if n >= count / 2 {
                (0..2).for_each(|c| sum[c] += frame[c] * frame[c])
            }
        }
        sum.map(|s| (s * 4. / count as f32).sqrt())
    }
    fn place(kind: Crossfeed, balance: f32) -> Place {
        let place = Place::default();
        place.set_crossfeed(kind);
        place.set_balance(balance);
        place
    }

    #[test]
    fn lows_reach_the_other_ear_and_highs_stay() {
        let mut last = 0.;
        for kind in [Crossfeed::Light, Crossfeed::Medium, Crossfeed::Strong] {
            let spread = |hz| heard(&mut Spread::new(&place(kind, 0.), RATE), hz, [1., 0.]);
            let ([near, far], [high, high_far]) = (spread(100.), spread(8000.));
            let apart = 20. * (near / far).log10();
            assert!((apart - kind.cut().1 as f32).abs() < 0.6, "{kind:?}: {apart} dB");
            assert!(high_far < 0.06 && high > 0.75 && high <= 1.01, "{kind:?}: {high} {high_far}");
            assert!(far > last, "each one more than the one before");
            last = far;
            // What is in the middle keeps its lows, and nothing gets louder than it was.
            let [l, r] = heard(&mut Spread::new(&place(kind, 0.), RATE), 60., [0.5; 2]);
            assert!((l - 0.5).abs() < 0.01 && l == r, "{kind:?}: {l} {r}");
        }
    }
    #[test]
    fn nothing_set_changes_no_sample_and_a_change_has_no_step() {
        let set = place(Crossfeed::Off, 0.);
        let mut spread = Spread::new(&set, RATE);
        let mut six = [0.3, -0.2, 0.1, 0.5, 0.6, 0.7];
        spread.frame(&mut six);
        assert_eq!(six, [0.3, -0.2, 0.1, 0.5, 0.6, 0.7]);
        let tone = |n: usize| [(n as f32 * 0.02).sin() * 0.7, (n as f32 * 0.02).cos() * 0.7];
        let (mut last, mut step) = (tone(0), 0f32);
        for n in 1..120_000 {
            match n {
                20_000 => set.set_crossfeed(Crossfeed::Strong),
                40_000 => set.set_crossfeed(Crossfeed::Light),
                50_000 => set.set_balance(-1.),
                70_000 => (set.set_balance(f32::NAN), set.set_crossfeed(Crossfeed::Off)).0,
                _ => (),
            }
            if n % 480 == 0 {
                spread.follow(&set)
            }
            let mut frame = tone(n);
            spread.frame(&mut frame);
            step = step.max((frame[0] - last[0]).abs()).max((frame[1] - last[1]).abs());
            if n == 69_000 {
                assert_eq!(frame[1], 0., "the right side is off")
            }
            if n < 20_000 || n > 110_000 {
                assert_eq!(frame, tone(n), "{n}")
            }
            last = frame;
        }
        assert!(step < 0.0165, "{step}, and the tone itself has steps of 0.014");
    }
    #[test]
    fn the_balance_only_takes_away() {
        for (b, sides) in [(0., [1., 1.]), (-0.25, [1., 0.75]), (1., [0., 1.]), (9., [0., 1.])] {
            let [l, r] = heard(&mut Spread::new(&place(Crossfeed::Off, b), RATE), 400., [0.6; 2]);
            assert!((l - 0.6 * sides[0]).abs() < 0.001 && (r - 0.6 * sides[1]).abs() < 0.001, "{b}: {l} {r}");
        }
    }
}
