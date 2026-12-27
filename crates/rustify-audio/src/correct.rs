//! The second bank of filters: free ones, with a frequency, a gain and a width each, that make up for what a pair
//! of headphones does to the sound. They come from a file as AutoEq and Equalizer APO write it.
use crate::eq::{Biquad, State};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// AutoEq makes ten at most. Files by hand have a few more.
const MOST: usize = 32;
/// How long the old filters are still heard after a change.
const FADE_SECS: f32 = 0.05;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shape {
    #[default]
    Peak,
    /// Everything below its frequency, or above.
    Low,
    High,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Filter {
    pub shape: Shape,
    pub hz: f32,
    pub db: f32,
    pub q: f32,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Correction {
    /// Comes first, so that no filter makes it too loud.
    pub preamp: f32,
    pub filters: Vec<Filter>,
}
/// Why a file has no filters for us.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unusable {
    /// There are none in it.
    Nothing,
    /// It is made for the many fixed bands of a graphic equalizer.
    Graphic,
    /// It has filters of a kind that is not known here, or other ones for each side. Without them the rest is wrong.
    Unknown,
}

impl Filter {
    fn sane(&self) -> bool {
        self.hz.is_finite() && (5. ..=40_000.).contains(&self.hz) && self.db.is_finite() && self.db.abs() <= 40. && self.q.is_finite() && (0.05..=100.).contains(&self.q)
    }
    /// After the formulas of Robert Bristow-Johnson, as in the programs these files are made for.
    fn biquad(&self, fs: f32) -> Biquad {
        let (sin, cos) = (std::f64::consts::TAU * (self.hz as f64 / fs as f64).min(0.49)).sin_cos();
        let a = 10f64.powf(self.db as f64 / 40.);
        let alpha = sin / (2. * self.q as f64);
        let (more, less, side) = (a + 1., a - 1., 2. * a.sqrt() * alpha);
        let (b, [a0, a1, a2]) = match self.shape {
            Shape::Peak => ([1. + alpha * a, -2. * cos, 1. - alpha * a], [1. + alpha / a, -2. * cos, 1. - alpha / a]),
            Shape::Low => (
                [a * (more - less * cos + side), 2. * a * (less - more * cos), a * (more - less * cos - side)],
                [more + less * cos + side, -2. * (less + more * cos), more + less * cos - side],
            ),
            Shape::High => (
                [a * (more + less * cos + side), -2. * a * (less + more * cos), a * (more + less * cos - side)],
                [more - less * cos + side, 2. * (less - more * cos), more - less * cos - side],
            ),
        };
        Biquad::new(b.map(|v| v / a0), [a1 / a0, a2 / a0])
    }
}
impl Correction {
    /// Reads the text of a file with parametric filters.
    pub fn parse(text: &str) -> Result<Self, Unusable> {
        let mut out = Self::default();
        let mut graphic = false;
        for line in text.trim_start_matches('\u{feff}').lines() {
            let line = line.trim();
            let Some((name, rest)) = line.split_once(':') else { continue };
            let name = name.trim().to_ascii_lowercase();
            // Some languages have a comma in their numbers.
            let rest = rest.replace(',', ".");
            let words: Vec<&str> = rest.split_whitespace().collect();
            match name.split_whitespace().next().unwrap_or_default() {
                "preamp" => out.preamp += words.first().and_then(|w| w.trim_end_matches("dB").parse::<f32>().ok()).filter(|v| v.abs() <= 60.).ok_or(Unusable::Unknown)?,
                "filter" => {
                    if words.first().is_some_and(|w| w.eq_ignore_ascii_case("off")) || words.iter().any(|w| w.eq_ignore_ascii_case("none")) {
                        continue;
                    }
                    out.filters.push(filter(&words).filter(Filter::sane).ok_or(Unusable::Unknown)?)
                }
                "graphiceq" => graphic = true,
                "channel" if !words.iter().all(|w| w.eq_ignore_ascii_case("all")) => return Err(Unusable::Unknown),
                _ => {}
            }
        }
        // One that changes nothing is none.
        out.filters.retain(|f| f.db != 0.);
        match out.filters.len() {
            0 if graphic => Err(Unusable::Graphic),
            0 => Err(Unusable::Nothing),
            _ if graphic => Err(Unusable::Unknown),
            n if n > MOST => Err(Unusable::Unknown),
            _ => Ok(out),
        }
    }
    /// One that was kept in a file may have been changed there.
    pub fn is_sane(&self) -> bool {
        self.preamp.is_finite() && self.preamp.abs() <= 60. && (1..=MOST).contains(&self.filters.len()) && self.filters.iter().all(Filter::sane)
    }
    /// What it does to a quiet tone, in dB.
    pub fn response_db(&self, fs: f32, frequencies: &[f32]) -> Vec<f32> {
        let fs = fs.max(1000.);
        let bank: Vec<Biquad> = self.filters.iter().map(|f| f.biquad(fs)).collect();
        let db = |hz: f32| {
            let w = std::f64::consts::TAU * (hz.min(fs * 0.5) / fs) as f64;
            self.preamp + bank.iter().map(|b| 10. * b.power(w).max(1e-12).log10()).sum::<f64>() as f32
        };
        frequencies.iter().map(|hz| db(*hz)).collect()
    }
}
/// `ON PK Fc 197 Hz Gain -3.0 dB Q 0.60`
fn filter(words: &[&str]) -> Option<Filter> {
    let after = |name: &str| {
        let at = words.iter().position(|w| w.eq_ignore_ascii_case(name))?;
        words[at + 1..].iter().find_map(|w| w.parse::<f32>().ok())
    };
    let mut kinds = words.iter().filter(|w| !w.eq_ignore_ascii_case("on"));
    let (shape, slope) = match kinds.next()?.to_ascii_uppercase().as_str() {
        "PK" | "PEQ" | "MODAL" => (Shape::Peak, None),
        // Without a width they have one that rises as steeply as it can without a bump.
        "LS" | "LSC" | "LSQ" => (Shape::Low, Some(std::f32::consts::FRAC_1_SQRT_2)),
        "HS" | "HSC" | "HSQ" => (Shape::High, Some(std::f32::consts::FRAC_1_SQRT_2)),
        _ => return None,
    };
    // `BW Oct 0.5` says how wide it is in octaves.
    let octaves = after("BW").map(|n| 1. / (2. * (std::f32::consts::LN_2 * 0.5 * n).sinh()));
    Some(Filter { shape, hz: after("Fc")?, db: after("Gain")?, q: after("Q").or(octaves).or(slope)? })
}

/// The filters as the audio thread takes them over, without any memory of its own to ask for.
#[derive(Clone, Copy, Debug)]
struct Plan {
    preamp: f32,
    filters: [Filter; MOST],
    count: usize,
}
/// What the listener has set.
#[derive(Debug)]
pub(crate) struct Wanted {
    plan: Mutex<Plan>,
    version: AtomicU64,
}
impl Default for Wanted {
    fn default() -> Self {
        let plan = Plan { preamp: 0., filters: [Filter::default(); MOST], count: 0 };
        Self { plan: Mutex::new(plan), version: AtomicU64::new(0) }
    }
}
impl Wanted {
    pub(crate) fn set(&self, c: Option<&Correction>) {
        let c = c.filter(|c| c.is_sane());
        let mut plan = self.plan.lock().unwrap_or_else(|e| e.into_inner());
        plan.preamp = c.map_or(0., |c| c.preamp);
        plan.count = c.map_or(0, |c| c.filters.len());
        if let Some(c) = c {
            plan.filters[..c.filters.len()].copy_from_slice(&c.filters)
        }
        self.version.fetch_add(1, Ordering::Release);
    }
}

struct Bank {
    amp: f32,
    count: usize,
    coeffs: [Biquad; MOST],
    states: Vec<[State; MOST]>,
}
impl Bank {
    fn new(channels: usize) -> Self {
        Self { amp: 1., count: 0, coeffs: [Biquad::default(); MOST], states: vec![[State::default(); MOST]; channels.max(1)] }
    }
    fn set(&mut self, plan: &Plan, fs: f32) {
        self.amp = 10f32.powf(plan.preamp / 20.);
        self.count = plan.count;
        for (to, f) in self.coeffs.iter_mut().zip(&plan.filters[..plan.count]) {
            *to = f.biquad(fs)
        }
        self.states.iter_mut().for_each(|s| *s = [State::default(); MOST])
    }
    fn is_plain(&self) -> bool {
        self.count == 0 && self.amp == 1.
    }
    #[inline]
    fn run(&mut self, channel: usize, x: f32) -> f32 {
        let mut y = (x * self.amp) as f64;
        for (state, c) in self.states[channel][..self.count].iter_mut().zip(&self.coeffs) {
            y = state.run(*c, y)
        }
        y as f32
    }
}
/// The part that runs in the output.
pub(crate) struct Corrector {
    fs: f32,
    version: u64,
    now: Bank,
    old: Bank,
    /// How much of the old filters is still heard.
    fade: f32,
    step: f32,
}
impl Corrector {
    pub(crate) fn new(wanted: &Wanted, fs: f32, channels: usize) -> Self {
        let mut out = Self { fs, version: u64::MAX, now: Bank::new(channels), old: Bank::new(channels), fade: 0., step: 1. / (FADE_SECS * fs) };
        // A new song begins with them.
        out.follow(wanted);
        out.fade = 0.;
        out
    }
    /// How many filters change the sound.
    pub(crate) fn count(&self) -> u32 {
        self.now.count as u32
    }
    /// Takes over what was set. Called once for a buffer. Whether something is new.
    pub(crate) fn follow(&mut self, wanted: &Wanted) -> bool {
        let version = wanted.version.load(Ordering::Acquire);
        // One change after the other, and audio never waits.
        if version == self.version || self.fade > 0. {
            return false;
        }
        let Ok(plan) = wanted.plan.try_lock() else { return false };
        std::mem::swap(&mut self.now, &mut self.old);
        self.now.set(&plan, self.fs);
        self.version = version;
        self.fade = 1.;
        true
    }
    #[inline]
    pub(crate) fn frame(&mut self, frame: &mut [f32]) {
        if self.fade <= 0. {
            if !self.now.is_plain() {
                frame.iter_mut().enumerate().for_each(|(c, x)| *x = self.now.run(c, *x))
            }
            return;
        }
        for (c, x) in frame.iter_mut().enumerate() {
            let (new, old) = (self.now.run(c, *x), self.old.run(c, *x));
            *x = new + (old - new) * self.fade
        }
        self.fade -= self.step
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eq::{EqRuntime, EqShared};
    use std::sync::Arc;

    const FILE: &str = "Preamp: -3.7 dB\r\nFilter 1: ON LSC Fc 105 Hz Gain -3.6 dB Q 0.70\r\nFilter 2: ON PK Fc 197 Hz Gain -3.0 dB Q 0.60\r\nFilter 3: ON PK Fc 2950 Hz Gain 3.7 dB Q 1.92\r\nFilter 4: ON HSC Fc 10000 Hz Gain -2.0 dB Q 0.70\r\n";

    #[test]
    fn a_file_of_autoeq_is_read() {
        let c = Correction::parse(FILE).unwrap();
        assert_eq!((c.preamp, c.filters.len()), (-3.7, 4));
        assert_eq!(c.filters[0], Filter { shape: Shape::Low, hz: 105., db: -3.6, q: 0.7 });
        assert_eq!(c.filters[2], Filter { shape: Shape::Peak, hz: 2950., db: 3.7, q: 1.92 });
        assert_eq!(c.filters[3].shape, Shape::High);
        assert!(c.is_sane())
    }
    #[test]
    fn files_of_other_programs_are_read_as_well() {
        let c = Correction::parse("\u{feff}# by hand\nPreamp: -6,5 dB\nFilter: ON PK Fc 1000 Hz Gain 0 dB Q 1\nFilter  1: ON  PEQ      Fc    63,5 Hz  Gain   4,1 dB  BW Oct 1\nFilter  2: OFF PK Fc 100 Hz Gain 9 dB Q 1\nFilter 3: ON None\nfilter 4: on hs fc 8000 hz gain -2 db\nDevice: all\nChannel: all").unwrap();
        assert_eq!((c.preamp, c.filters.len()), (-6.5, 2));
        assert_eq!((c.filters[0].hz, c.filters[0].db), (63.5, 4.1));
        assert!((c.filters[0].q - 1.414).abs() < 0.001, "an octave wide: {}", c.filters[0].q);
        assert_eq!((c.filters[1].shape, c.filters[1].q), (Shape::High, std::f32::consts::FRAC_1_SQRT_2));
    }
    #[test]
    fn a_file_that_would_sound_wrong_is_refused() {
        let no = |text: &str| Correction::parse(text).unwrap_err();
        assert_eq!([no(""), no("hello"), no("Preamp: -3 dB")], [Unusable::Nothing; 3]);
        assert_eq!(no("GraphicEQ: 20 -1.0; 21 -1.1; 22 -1.2"), Unusable::Graphic);
        for text in [
            "Filter 1: ON HP Fc 30 Hz",
            "Filter 1: ON PK Fc 100 Hz Gain 3 dB",
            "Filter 1: ON PK Fc 0 Hz Gain 3 dB Q 1",
            "Filter 1: ON PK Fc 100 Hz Gain 300 dB Q 1",
            "Channel: L\nFilter 1: ON PK Fc 100 Hz Gain 3 dB Q 1",
        ] {
            assert_eq!(no(text), Unusable::Unknown, "{text}")
        }
        let many: String = (0..40).map(|n| format!("Filter {n}: ON PK Fc {} Hz Gain 1 dB Q 1\n", 100 + n)).collect();
        assert_eq!(no(&many), Unusable::Unknown);
    }
    #[test]
    fn a_filter_does_what_it_says() {
        let at = |f: Filter, hz: f32| Correction { preamp: -1., filters: vec![f] }.response_db(48_000., &[hz])[0] + 1.;
        let peak = Filter { shape: Shape::Peak, hz: 1000., db: 6., q: 1.41 };
        assert!((at(peak, 1000.) - 6.).abs() < 0.01 && at(peak, 60.).abs() < 0.1 && at(peak, 15_000.).abs() < 0.1);
        let low = Filter { shape: Shape::Low, hz: 105., db: -4., q: 0.7 };
        assert!((at(low, 10.) + 4.).abs() < 0.1 && (at(low, 105.) + 2.).abs() < 0.1 && at(low, 5000.).abs() < 0.05);
        let high = Filter { shape: Shape::High, hz: 10_000., db: 3., q: 0.7 };
        assert!((at(high, 23_000.) - 3.).abs() < 0.1 && at(high, 200.).abs() < 0.05);
    }

    fn level(chain: &mut EqRuntime, hz: f32, frames: usize) -> f32 {
        let mut most = 0f32;
        for n in 0..frames {
            if n % 480 == 0 {
                chain.begin_buffer()
            }
            let x = (n as f32 * hz * std::f32::consts::TAU / 48_000.).sin() * 0.25;
            let mut frame = [x, -x];
            chain.frame(&mut frame, 1.);
            assert!((frame[0] + frame[1]).abs() < 1e-5, "both sides get the same");
            if n > frames / 2 {
                most = most.max(frame[0])
            }
        }
        20. * (most / 0.25).log10()
    }
    #[test]
    fn the_sound_gets_the_curve_that_is_drawn() {
        let eq = Arc::new(EqShared::new());
        let c = Correction::parse(FILE).unwrap();
        eq.set_correction(Some(&c));
        // It does not need the equalizer.
        let mut chain = EqRuntime::new(eq.clone(), 48_000., 2);
        // The last one is no even part of the rate, so that a sample meets its top.
        for hz in [50., 200., 1000., 3000., 11_987.] {
            let (heard, drawn) = (level(&mut chain, hz, 48_000), c.response_db(48_000., &[hz])[0]);
            assert!((heard - drawn).abs() < 0.06, "{hz} Hz: {heard} and {drawn}");
        }
        assert_eq!(eq.live().filters, 4);
        eq.set_correction(None);
        level(&mut chain, 1000., 9600);
        assert_eq!(eq.live().filters, 0);
        let mut frame = [0.123, -0.456];
        chain.frame(&mut frame, 1.);
        assert_eq!(frame, [0.123, -0.456], "and then it is not touched at all");
    }
    #[test]
    fn another_model_comes_without_a_click() {
        let eq = Arc::new(EqShared::new());
        let mut chain = EqRuntime::new(eq.clone(), 48_000., 2);
        let one = Correction::parse(FILE).unwrap();
        let two = Correction { preamp: 0., filters: vec![Filter { shape: Shape::Low, hz: 100., db: 6., q: 0.7 }] };
        let (mut last, mut jump) = (0f32, 0f32);
        for n in 0..96_000 {
            if n % 480 == 0 {
                chain.begin_buffer()
            }
            match n {
                9_600 => eq.set_correction(Some(&one)),
                30_000 => eq.set_correction(Some(&two)),
                // Before the last one is there.
                30_500 => eq.set_correction(Some(&one)),
                60_000 => eq.set_correction(None),
                _ => {}
            }
            let x = (n as f32 * 220. * std::f32::consts::TAU / 48_000.).sin() * 0.4;
            let mut frame = [x, x];
            chain.frame(&mut frame, 1.);
            jump = jump.max((frame[0] - last).abs());
            last = frame[0]
        }
        assert!(jump < 0.025, "a jump of {jump}, and the tone itself makes steps of 0.0115");
        assert!(!Correction { preamp: f32::NAN, ..one }.is_sane())
    }
}
