//! Finds the places of a song that sound alike, and ways through the song that jump from one to the other. That
//! makes it longer or shorter, and nobody hears a cut. All jumps are from the beginning of a bar to that of
//! another.
use crate::local::StreamDecoder;
use symphonia::core::dsp::{complex::Complex, fft::Fft};

/// A jump inside a song, in ms from its beginning.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Leap {
    pub from: f64,
    pub to: f64,
}
impl Leap {
    /// By how much the song gets longer.
    pub fn gain(self) -> f64 {
        self.from - self.to
    }
}

/// No song is made longer than that, unless it has no end at all.
pub const LONGEST_MS: f64 = 600_000.;
/// What is longer than that is no song, and looking at it takes too much memory.
const TOO_LONG: f64 = 1_200_000.;
/// The sound is looked at with about so many samples in a second. Higher tones say little about a place.
const RATE: f64 = 11_025.;
const SIZE: usize = 2048;
const HOP: usize = 512;
const TONES: usize = 12;
const BANDS: usize = 10;
/// A beat is described by its two halves.
const HALF: usize = TONES + BANDS;
/// How much the beats around two places count, from the fourth before them on.
const AROUND: [f32; 12] = [0.3, 0.4, 0.6, 0.9, 1., 1., 0.9, 0.8, 0.6, 0.5, 0.4, 0.3];
/// 0 is the same sound twice, and two places of a song have about 1 between them.
const ALIKE: f32 = 0.5;
/// So many places are kept for a bar, and so many jumps for a song.
const EACH: usize = 5;
const MOST: usize = 260;
/// So many bars are played after a jump before there is another one.
const RUN: usize = 4;

#[derive(Clone, Debug)]
struct Way {
    from: usize,
    to: usize,
    unlike: f32,
    leap: Leap,
}

/// What is known of a song that can be made longer.
#[derive(Clone, Debug, Default)]
pub struct Places {
    /// Where the bars begin, and at last where the song ends.
    bars: Vec<f64>,
    /// In the order of the bars they begin at.
    ways: Vec<Way>,
    lengths: Vec<u32>,
}

/// The sound of a song in one channel and few samples.
struct Sound {
    samples: Vec<f32>,
    rate: f64,
}
impl Sound {
    fn read(mut song: StreamDecoder, wanted: &dyn Fn() -> bool) -> Option<Self> {
        let every = (song.rate as f64 / RATE).round().max(1.) as usize;
        let (channels, rate) = (song.channels.max(1), song.rate as f64 / every as f64);
        let mut samples = Vec::with_capacity((song.duration_ms as f64 / 1000. * rate).min(TOO_LONG / 1000. * rate) as usize);
        let (mut sum, mut count) = (0., 0);
        loop {
            for frame in song.samples().chunks_exact(channels) {
                sum += frame.iter().sum::<f32>();
                count += 1;
                if count == every {
                    samples.push(sum / (every * channels) as f32);
                    (sum, count) = (0., 0)
                }
            }
            if samples.len() as f64 > TOO_LONG / 1000. * rate {
                return None;
            }
            match song.advance() {
                Ok(true) if wanted() => (),
                Ok(false) => return Some(Self { samples, rate }),
                _ => return None,
            }
        }
    }
    fn ms(&self) -> f64 {
        self.samples.len() as f64 * 1000. / self.rate
    }
    /// The spectrum of every window of `size` samples, `hop` after each other.
    fn windows(&self, size: usize, hop: usize, mut each: impl FnMut(usize, &[Complex])) {
        let fft = Fft::new(size);
        let shape: Vec<f32> = (0..size).map(|i| 0.5 - 0.5 * (i as f32 * std::f32::consts::TAU / size as f32).cos()).collect();
        let mut work = vec![Complex::default(); size];
        for (n, start) in (0..self.samples.len().saturating_sub(size)).step_by(hop).enumerate() {
            for ((w, x), s) in work.iter_mut().zip(&self.samples[start..]).zip(&shape) {
                *w = Complex::new(x * s, 0.)
            }
            fft.fft_inplace(&mut work);
            each(n, &work[..size / 2])
        }
    }
    /// The beats of a song nobody has counted yet, with the first one of each bar. They come from how much louder
    /// the sound gets from one moment to the next.
    fn beats(&self) -> Vec<(f64, bool)> {
        const FINE: usize = 512;
        const STEP: usize = 128;
        let mut last = [0f32; FINE / 2];
        let (mut rises, mut lows) = (Vec::new(), Vec::new());
        self.windows(FINE, STEP, |_, bins| {
            let (mut rise, mut low) = (0., 0.);
            for (k, (bin, last)) in bins.iter().zip(&mut last).enumerate() {
                let now = (1. + 100. * (bin.re * bin.re + bin.im * bin.im).sqrt()).ln();
                let up = (now - *last).max(0.);
                rise += up;
                if k < 8 {
                    low += up
                }
                *last = now
            }
            rises.push(rise);
            lows.push(low)
        });
        let per_second = self.rate / STEP as f64;
        let ms = |n: usize| (n * STEP + FINE / 2) as f64 * 1000. / self.rate;
        // Only what stands out from the second around it is a beat.
        let near = per_second as usize / 2;
        let mut strong: Vec<f32> = (0..rises.len()).map(|n| {
            let around = &rises[n.saturating_sub(near)..(n + near).min(rises.len())];
            (rises[n] - around.iter().sum::<f32>() / around.len() as f32).max(0.)
        }).collect();
        let loud = (strong.iter().map(|x| x * x).sum::<f32>() / strong.len().max(1) as f32).sqrt();
        if loud < 1e-3 {
            return Vec::new();
        }
        strong.iter_mut().for_each(|x| *x /= loud);
        // How far the beats are apart. The ear prefers two in a second.
        let lags = (per_second * 60. / 200.) as usize..=(per_second * 60. / 50.) as usize;
        let fits = |lag: usize| {
            let same: f32 = strong.iter().zip(strong.iter().skip(lag)).map(|(a, b)| a * b).sum();
            let off = (lag as f64 / per_second / 0.5).log2() as f32;
            same * (-0.5 * off * off).exp()
        };
        let Some(beat) = lags.map(|lag| (lag, fits(lag))).max_by(|a, b| a.1.total_cmp(&b.1)).map(|b| b.0) else { return Vec::new() };
        // The way through the song that has the most sound on its beats, and keeps its time.
        let (mut score, mut before) = (strong.clone(), vec![usize::MAX; strong.len()]);
        for n in beat..strong.len() {
            let best = (n.saturating_sub(beat * 2)..=n - beat / 2).map(|m| {
                let off = ((n - m) as f32 / beat as f32).ln();
                (m, score[m] - 120. * off * off)
            }).max_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((m, s)) = best.filter(|b| b.1 > 0.) {
                (score[n], before[n]) = (score[n] + s, m)
            }
        }
        let tail = strong.len().saturating_sub(beat * 2);
        let Some(mut at) = (tail..strong.len()).max_by(|a, b| score[*a].total_cmp(&score[*b])) else { return Vec::new() };
        let mut found = vec![at];
        while before[at] != usize::MAX {
            at = before[at];
            found.push(at)
        }
        found.reverse();
        // Most bars begin with something low.
        let first = (0..4).max_by(|a, b| {
            let low = |p: usize| found.iter().skip(p).step_by(4).map(|n| lows[n.saturating_sub(1)..(n + 2).min(lows.len())].iter().fold(0f32, |a, b| a.max(*b))).sum::<f32>();
            low(*a).total_cmp(&low(*b))
        }).unwrap_or(0);
        found.iter().enumerate().map(|(i, n)| (ms(*n), i % 4 == first)).collect()
    }
    /// What each beat sounds like: which tones there are, and how loud it is from the lows to the highs.
    fn describe(&self, beats: &[f64]) -> Vec<[f32; 2 * HALF]> {
        let bin = self.rate / SIZE as f64;
        // The tone and the band of every line of the spectrum.
        let place: Vec<(Option<usize>, Option<usize>)> = (0..SIZE / 2).map(|k| {
            let hz = k as f64 * bin;
            let tone = (60. ..2000.).contains(&hz).then(|| (12. * (hz / 440.).log2()).round().rem_euclid(12.) as usize);
            let band = (40. ..5000.).contains(&hz).then(|| ((hz / 40.).log2() / 125f64.log2() * BANDS as f64) as usize);
            (tone, band)
        }).collect();
        let mut out = vec![[0f32; 2 * HALF]; beats.len()];
        let mut counts = vec![[0f32; 2]; beats.len()];
        self.windows(SIZE, HOP, |n, bins| {
            let ms = (n * HOP + SIZE / 2) as f64 * 1000. / self.rate;
            let Some(i) = beats.partition_point(|b| *b <= ms).checked_sub(1) else { return };
            let length = beats.get(i + 1).map_or(500., |next| next - beats[i]);
            if ms - beats[i] >= length {
                return;
            }
            let half = (ms - beats[i] >= length * 0.5) as usize;
            let (mut tones, mut bands) = ([0f32; TONES], [0f32; BANDS]);
            for (bin, (tone, band)) in bins.iter().zip(&place) {
                let power = bin.re * bin.re + bin.im * bin.im;
                if let Some(t) = tone {
                    tones[*t] += power.sqrt()
                }
                if let Some(b) = band {
                    bands[*b] += power
                }
            }
            let to = &mut out[i][half * HALF..][..HALF];
            to.iter_mut().zip(tones.into_iter().chain(bands.map(|b| (b + 1e-3).ln()))).for_each(|(to, x)| *to += x);
            counts[i][half] += 1.
        });
        for (beat, counts) in out.iter_mut().zip(counts) {
            for (half, count) in beat.chunks_exact_mut(HALF).zip(counts) {
                half[TONES..].iter_mut().for_each(|x| *x /= count.max(1.));
                let whole = half[..TONES].iter().map(|x| x * x).sum::<f32>().sqrt();
                half[..TONES].iter_mut().for_each(|x| *x /= whole.max(1e-6))
            }
            // A quick beat can be over between two windows.
            if counts[1] == 0. {
                let (a, b) = beat.split_at_mut(HALF);
                b.copy_from_slice(a)
            }
        }
        out
    }
    /// By how many ms `b` has to be moved, so that the sound around it lies on that around `a`.
    fn offset(&self, a: f64, b: f64) -> f64 {
        let at = |ms: f64| (ms * self.rate / 1000.) as isize;
        let (before, after, most) = (at(60.), at(140.), at(25.));
        let get = |i: isize| usize::try_from(i).ok().and_then(|i| self.samples.get(i)).copied().unwrap_or(0.);
        let (a, b) = (at(a), at(b));
        let fits = |lag: isize, step: usize| {
            let (mut both, mut whole) = (0f32, 1e-6f32);
            for i in (-before..after).step_by(step) {
                let (x, y) = (get(a + i), get(b + lag + i));
                both += x * y;
                whole += y * y
            }
            both / whole.sqrt()
        };
        let best = |lags: &mut dyn Iterator<Item = isize>, step: usize| lags.map(|l| (l, fits(l, step))).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((0, 0.));
        let (rough, _) = best(&mut (-most..=most).step_by(3), 4);
        let (fine, how) = best(&mut (rough - 3..=rough + 3), 1);
        let own = (-before..after).map(|i| get(a + i).powi(2)).sum::<f32>().sqrt();
        // Where the waves have nothing to do with each other, the beats are right as they are.
        if how < own * 0.35 { 0. } else { fine as f64 * 1000. / self.rate }
    }
}

/// How far two beats are from each other.
struct Measure {
    /// How different the tones of two beats of this song are.
    tones: f32,
    bands: [f32; BANDS],
}
impl Measure {
    fn new(beats: &[[f32; 2 * HALF]]) -> Self {
        let n = beats.len().max(1) as f32;
        let bands = std::array::from_fn(|b| {
            let of = |x: &[f32; 2 * HALF]| x[TONES + b];
            let mean = beats.iter().map(of).sum::<f32>() / n;
            // A song that is always as loud must not have its noise counted.
            (beats.iter().map(|x| (of(x) - mean).powi(2)).sum::<f32>() / n).sqrt().max(0.35)
        });
        let pairs = beats.len() / 3;
        let tones = (0..pairs).map(|i| apart(&beats[i][..TONES], &beats[(i * 7 + pairs) % beats.len()][..TONES])).sum::<f32>() / pairs.max(1) as f32;
        Self { tones: tones.max(0.06), bands }
    }
    fn between(&self, a: &[f32; 2 * HALF], b: &[f32; 2 * HALF]) -> f32 {
        let half = |a: &[f32], b: &[f32]| {
            let tones = apart(&a[..TONES], &b[..TONES]) / self.tones;
            let bands = a[TONES..].iter().zip(&b[TONES..]).zip(&self.bands).map(|((a, b), s)| ((a - b) / s).powi(2)).sum::<f32>() / BANDS as f32;
            0.5 * tones + 0.5 * (bands * 0.5).sqrt()
        };
        0.5 * (half(&a[..HALF], &b[..HALF]) + half(&a[HALF..], &b[HALF..]))
    }
}
fn apart(a: &[f32], b: &[f32]) -> f32 {
    (1. - a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>()).max(0.)
}

impl Places {
    /// Reads a whole song, which takes about a second. `beats` are where they are known already, with the first
    /// one of each bar. `None` if it cannot be read, or is no longer `wanted`.
    pub fn find(song: StreamDecoder, beats: &[(u32, bool)], wanted: impl Fn() -> bool) -> Option<Self> {
        let sound = Sound::read(song, &wanted)?;
        let mut beats: Vec<(f64, bool)> = beats.iter().map(|b| (b.0 as f64, b.1)).filter(|b| b.0 < sound.ms()).collect();
        if beats.len() < 16 {
            beats = sound.beats()
        }
        if !beats.iter().any(|b| b.1) {
            beats.iter_mut().step_by(4).for_each(|b| b.1 = true)
        }
        let times: Vec<f64> = beats.iter().map(|b| b.0).collect();
        let bars: Vec<usize> = (0..beats.len()).filter(|i| beats[*i].1).collect();
        if bars.len() < 2 * RUN || !wanted() {
            return Some(Self::default());
        }
        let described = sound.describe(&times);
        let measure = Measure::new(&described);
        let mut pairs = Vec::new();
        for (n, a) in bars.iter().enumerate() {
            for (m, b) in bars.iter().enumerate().skip(n + 2) {
                let (mut sum, mut weight) = (0., 0.);
                for (k, w) in AROUND.iter().enumerate() {
                    let (Some(i), Some(j)) = ((a + k).checked_sub(4), (b + k).checked_sub(4)) else { continue };
                    let (Some(i), Some(j)) = (described.get(i), described.get(j)) else { continue };
                    sum += w * measure.between(i, j);
                    weight += w;
                    // Nothing can make up for so much.
                    if sum > ALIKE * 9. {
                        break;
                    }
                }
                let unlike = sum / f32::max(weight, 1.);
                if unlike < ALIKE && b + 4 < described.len() {
                    pairs.push((n, m, unlike))
                }
            }
            if !wanted() {
                return None;
            }
        }
        pairs.sort_by(|a, b| a.2.total_cmp(&b.2));
        let mut kept = vec![0; bars.len()];
        pairs.retain(|(n, m, _)| {
            let room = kept[*n] < EACH && kept[*m] < EACH;
            if room {
                kept[*n] += 1;
                kept[*m] += 1
            }
            room
        });
        pairs.truncate(MOST);
        let mut ways = Vec::with_capacity(pairs.len() * 2);
        for (n, m, unlike) in pairs {
            let (a, b) = (times[bars[n]], times[bars[m]]);
            let off = sound.offset(a, b);
            ways.push(Way { from: n, to: m, unlike, leap: Leap { from: a, to: b + off } });
            ways.push(Way { from: m, to: n, unlike, leap: Leap { from: b, to: (a - off).max(0.) } })
        }
        Some(Self::new(bars.iter().map(|b| times[*b]).chain([sound.ms()]).collect(), ways))
    }
    fn new(bars: Vec<f64>, mut ways: Vec<Way>) -> Self {
        let end = bars.len().saturating_sub(1);
        // The beginning and the end of the song stay what they are.
        ways.retain(|w| w.from >= RUN.min(end / 4) && w.to + RUN <= end);
        ways.sort_by_key(|w| w.from);
        let mut out = Self { bars, ways, lengths: Vec::new() };
        out.lengths = out.find_lengths();
        out
    }
    /// Whether there is any place to go back from.
    pub fn can_grow(&self) -> bool {
        self.ways.iter().any(|w| w.leap.gain() > 0.)
    }
    /// How long the song can get, in ms, from the shortest to the longest.
    pub fn lengths(&self) -> &[u32] {
        &self.lengths
    }
    fn end(&self) -> usize {
        self.bars.len().saturating_sub(1)
    }
    /// The length of a usual bar.
    fn bar(&self) -> f64 {
        let mut all: Vec<f64> = self.bars.windows(2).map(|w| w[1] - w[0]).collect();
        all.sort_by(f64::total_cmp);
        all.get(all.len() / 2).copied().unwrap_or(2000.).max(200.)
    }
    fn find_lengths(&self) -> Vec<u32> {
        let (end, bar) = (self.end(), self.bar());
        if self.ways.is_empty() {
            return Vec::new();
        }
        let whole = self.bars[end];
        let most = (LONGEST_MS / bar) as usize;
        let table = self.table(0, most, &vec![0.; self.ways.len()], &|_| true);
        (1..=most).filter(|t| table.cost[t * (end + 1) + end].is_finite()).map(|t| (whole + (t as f64 - end as f64) * bar).max(0.) as u32).collect()
    }
    /// The cheapest way to be at every bar after every number of bars.
    fn table(&self, start: usize, most: usize, dear: &[f32], open: &dyn Fn(&Way) -> bool) -> Table {
        let end = self.end();
        let wide = end + 1;
        let mut t = Table { cost: vec![f32::INFINITY; (most + 1) * wide], back: vec![0; (most + 1) * wide] };
        t.cost[start] = 0.;
        let first: Vec<usize> = (0..=wide).map(|p| self.ways.partition_point(|w| w.from < p)).collect();
        for n in 0..most {
            for p in 0..end {
                let cost = t.cost[n * wide + p];
                if !cost.is_finite() {
                    continue;
                }
                let mut reach = |at: usize, cost: f32, back: u32| {
                    if cost < t.cost[at] {
                        (t.cost[at], t.back[at]) = (cost, back)
                    }
                };
                reach((n + 1) * wide + p + 1, cost, 1);
                if n + RUN > most {
                    continue;
                }
                for i in first[p]..first[p + 1] {
                    let w = &self.ways[i];
                    if open(w) {
                        reach((n + RUN) * wide + w.to + RUN, cost + price(w) + dear[i], i as u32 + 2)
                    }
                }
            }
        }
        t
    }
    /// The jumps that make the song `extra` ms longer from the place `at` on, or shorter, as near as they can get
    /// to it. They are few, sound as alike as possible, and are not always the same ones.
    pub fn plan(&self, at: f64, extra: f64, without: &[Leap]) -> Vec<Leap> {
        let (end, bar) = (self.end(), self.bar());
        let start = self.bars.partition_point(|b| *b < at);
        if start >= end || extra.abs() < bar * 0.5 || self.ways.is_empty() {
            return Vec::new();
        }
        let wide = end + 1;
        let want = ((end - start) as f64 + extra / bar).round().max(1.) as usize;
        let most = want + 8;
        let open = |w: &Way| !without.contains(&w.leap);
        let mut dear = vec![0f32; self.ways.len()];
        let mut best: Option<(f32, Vec<usize>)> = None;
        for _ in 0..6 {
            let table = self.table(start, most, &dear, &open);
            let off = |t: usize| t.abs_diff(want) as f32 * 0.3;
            let Some(t) = (1..=most).filter(|t| table.cost[t * wide + end].is_finite()).min_by(|a, b| {
                let all = |t: usize| table.cost[t * wide + end] + off(t);
                all(*a).total_cmp(&all(*b))
            }) else { break };
            let way = table.way(t, end, wide, start, &self.ways);
            let mut uses = vec![0u16; self.ways.len()];
            way.iter().for_each(|w| uses[*w] += 1);
            let again: f32 = uses.iter().map(|n| (n * n.saturating_sub(1)) as f32 * 0.5).sum();
            let cost = way.iter().map(|w| price(&self.ways[*w])).sum::<f32>() + again * 0.8 + off(t);
            for (d, n) in dear.iter_mut().zip(&uses) {
                *d += n.saturating_sub(1) as f32 * 0.7
            }
            if best.as_ref().is_none_or(|b| cost < b.0 - 1e-3) {
                best = Some((cost, way))
            }
            if again == 0. {
                break;
            }
        }
        best.map_or_else(Vec::new, |b| b.1.into_iter().map(|w| self.ways[w].leap).collect())
    }
    /// The next `count` jumps of a song that has no end, from the place `at` on. It never gets to where no way
    /// leads back from, if it is not there already.
    pub fn wander(&self, at: f64, count: usize, seed: u64, without: &[Leap]) -> Vec<Leap> {
        let mut seed = seed | 1;
        let mut chance = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 40) as f32 / (1u64 << 24) as f32
        };
        let open: Vec<&Way> = self.ways.iter().filter(|w| !without.contains(&w.leap)).collect();
        let last = open.iter().filter(|w| w.from > w.to).map(|w| w.from).max();
        let mut out = Vec::new();
        let (mut p, Some(last)) = (self.bars.partition_point(|b| *b < at), last) else { return out };
        let mut uses = vec![0u8; open.len()];
        while out.len() < count {
            // After eight bars at least, if there is still a way then.
            let ahead = |run: usize| {
                let fits = move |w: &Way| w.from >= p + run && w.from <= last && w.to + RUN <= last;
                open.iter().enumerate().filter(move |(_, w)| fits(w))
            };
            let run = [2 * RUN, RUN, 0].into_iter().find(|run| ahead(*run).next().is_some());
            let Some(run) = run else { break };
            let weight = |i: usize, w: &Way| (-6. * w.unlike).exp() / (1. + 3. * uses[i] as f32) * if w.from > w.to { 1. } else { 0.4 } * ((w.from.abs_diff(w.to)) as f32 / 8.).min(1.);
            let mut left = chance() * ahead(run).map(|(i, w)| weight(i, w)).sum::<f32>();
            let chosen = ahead(run).find(|(i, w)| {
                left -= weight(*i, w);
                left <= 0.
            }).or_else(|| ahead(run).last());
            let Some((i, w)) = chosen else { break };
            uses[i] = uses[i].saturating_add(1);
            out.push(w.leap);
            p = w.to
        }
        out
    }
}
/// What a jump costs on the way: each could be heard, and one that repeats a few bars will be noticed.
fn price(w: &Way) -> f32 {
    1. + 3. * w.unlike + (1. - w.from.abs_diff(w.to) as f32 / 8.).max(0.)
}
struct Table {
    cost: Vec<f32>,
    /// How it was reached: 1 from the bar before, and more by a jump.
    back: Vec<u32>,
}
impl Table {
    fn way(&self, mut t: usize, mut p: usize, wide: usize, start: usize, ways: &[Way]) -> Vec<usize> {
        let mut out = Vec::new();
        while (t, p) != (0, start) {
            match self.back[t * wide + p] {
                0 => break,
                1 => (t, p) = (t - 1, p - 1),
                n => {
                    let i = n as usize - 2;
                    out.push(i);
                    (t, p) = (t - RUN, ways[i].from)
                }
            }
        }
        out.reverse();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playback::clicks::wav;

    const TONE: f32 = std::f32::consts::TAU;
    /// Twice a second a drum with a chord, which is another one in every bar. `parts` says which chords.
    fn song(parts: &[[i32; 4]]) -> StreamDecoder {
        let (rate, bar) = (22_050u32, 2.);
        let frames = (parts.len() as f32 * 4. * bar * rate as f32) as usize;
        let parts = parts.to_vec();
        let mut noise = 1u32;
        wav(rate, 1, (0..frames).map(move |n| {
            let t = n as f32 / rate as f32;
            let at = (t / bar) as usize;
            let root = parts[at / 4][at % 4];
            let (beat, count) = (t % 0.5, (t / 0.5) as usize % 4);
            let hz = |half: i32| 220. * 2f32.powf(half as f32 / 12.);
            let chord: f32 = [0, 4, 7].iter().map(|k| (t * hz(root + k) * TONE).sin()).sum::<f32>() * 0.09 * (-beat * 2.).exp();
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let hiss = (noise as f32 / u32::MAX as f32 - 0.5) * (-beat * 40.).exp() * 0.2;
            let kick = if count == 0 { 0.5 } else { 0.12 } * (beat * 60. * TONE).sin() * (-beat * 18.).exp();
            chord + hiss + kick
        }))
    }
    const A: [i32; 4] = [0, 5, 7, 3];
    const B: [i32; 4] = [9, 2, 10, 6];
    fn verse_and_chorus() -> StreamDecoder {
        song(&[[1, 8, 4, 11], A, A, B, B, A, A, B, B, [6, 11, 1, 8]])
    }
    fn grid(ms: u32) -> Vec<(u32, bool)> {
        (0..ms / 500).map(|n| (n * 500, n % 4 == 0)).collect()
    }
    /// How long it gets with these jumps, if each is ahead of where the last one went to.
    fn total(places: &Places, plan: &[Leap]) -> f64 {
        let mut at = 0.;
        for l in plan {
            assert!(l.from > at, "{l:?} is behind {at}");
            at = l.to
        }
        places.bars[places.end()] + plan.iter().map(|l| l.gain()).sum::<f64>()
    }

    #[test]
    fn a_song_gets_longer_and_shorter_where_it_repeats_itself() {
        let p = Places::find(verse_and_chorus(), &grid(80_000), || true).unwrap();
        assert!(p.can_grow());
        // Verse and chorus come back after 32 seconds, and the four chords of a verse after 8.
        for w in &p.ways {
            let bars = w.leap.gain().abs() / 2000.;
            assert!((bars - bars.round()).abs() < 0.003, "{w:?}");
            assert!([4, 8, 12, 16, 20].contains(&(bars.round() as i32)), "{w:?}")
        }
        assert!(p.ways.iter().any(|w| (w.leap.gain() - 32_000.).abs() < 4.));
        assert!(p.lengths()[0] < 60_000 && *p.lengths().last().unwrap() > 590_000, "{:?}", p.lengths());
        for extra in [32_000., 100_000., 300_000., 520_000.] {
            let plan = p.plan(0., extra, &[]);
            let got = total(&p, &plan) - 80_000.;
            assert!((got - extra).abs() < 4100., "{got} instead of {extra}: {plan:?}");
        }
        assert_eq!(p.plan(0., 32_000., &[]).len(), 1);
        let short = p.plan(0., -32_000., &[]);
        assert!((total(&p, &short) - 48_000.).abs() < 4100. && short.iter().all(|l| l.from >= 8000. && l.to <= 72_000.), "{short:?}");
        assert!(p.plan(0., 200., &[]).is_empty() && p.plan(79_000., 50_000., &[]).is_empty());
        // One that is taken out is not used.
        let first = p.plan(0., 32_000., &[])[0];
        let other = p.plan(0., 32_000., &[first]);
        assert!(!other.contains(&first) && (total(&p, &other) - 112_000.).abs() < 4100., "{other:?}");
        // And it can start in the middle.
        assert!(p.plan(50_000., 60_000., &[])[0].from >= 50_000.);
        // Without an end it goes on and on, and not always in the same way.
        let way = p.wander(3000., 300, 7, &[]);
        assert_eq!(way.len(), 300);
        total(&p, &way);
        let mut kinds: Vec<_> = way.iter().map(|l| (l.from as i64, l.to as i64)).collect();
        kinds.sort();
        kinds.dedup();
        assert!(kinds.len() > 8, "{kinds:?}");
    }

    #[test]
    fn the_beats_are_found_where_nobody_knows_them() {
        let sound = Sound::read(verse_and_chorus(), &|| true).unwrap();
        let beats = sound.beats();
        assert!((150..=161).contains(&beats.len()), "{}", beats.len());
        for w in beats.windows(2) {
            assert!((w[1].0 - w[0].0 - 500.).abs() < 40., "{w:?}")
        }
        let firsts: Vec<_> = beats.iter().filter(|b| b.1).collect();
        assert!(firsts.iter().all(|b| { let off = b.0 % 2000.; off < 60. || off > 1940. }), "{:?}", &firsts[..4]);
        assert!(Places::find(verse_and_chorus(), &[], || true).unwrap().can_grow());
    }

    #[test]
    fn a_song_that_never_repeats_itself_says_so() {
        // Another chord with another loudness in every bar.
        let parts: Vec<[i32; 4]> = vec![[0, 1, 2, 3], [4, 5, 6, 7], [8, 9, 10, 11]];
        let p = Places::find(song(&parts), &grid(24_000), || true).unwrap();
        assert!(!p.can_grow() && p.lengths().is_empty(), "{:?}", p.ways);
        assert!(p.plan(0., 60_000., &[]).is_empty() && p.wander(0., 5, 1, &[]).is_empty());
        let quiet = wav(22_050, 1, (0..22_050 * 30).map(|_| 0.));
        assert!(!Places::find(quiet, &[], || true).unwrap().can_grow());
        assert!(Places::find(verse_and_chorus(), &[], || false).is_none(), "nobody wants it any more");
    }
}
