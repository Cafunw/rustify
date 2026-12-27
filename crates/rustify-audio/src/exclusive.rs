//! Rustify alone on a device: the samples go there as they are, and the system neither mixes other sounds in nor
//! brings them to another rate. What a device takes is only found out by asking for it, from the best to the least.
//!
//! Everything that can be decided without a device is in here and does not know the system. `wasapi.rs` has the rest.
#![cfg_attr(not(windows), allow(dead_code))]
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Whether this system lets a program do it.
pub const EXCLUSIVE: bool = cfg!(windows);
/// In front of the ID of an output that is to be used alone.
const SCHEME: &str = "exclusive|";

/// The ID that opens `output` for Rustify alone. It is shared after all where that does not work.
pub fn exclusive_id(output: Option<&str>) -> String {
    format!("{SCHEME}{}", output.unwrap_or_default())
}
/// Whether an output is wanted alone, and its own ID.
pub(crate) fn split(id: Option<&str>) -> (bool, Option<&str>) {
    match id.and_then(|id| id.strip_prefix(SCHEME)) {
        Some(id) => (true, Some(id).filter(|id| !id.is_empty())),
        None => (false, id),
    }
}

/// What became of the wish to have a device alone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Exclusive {
    Held {
        rate: u32,
        bits: u32,
        /// What is left of every sample after the volume of the system, 1 being all of it. The mixer that does this
        /// for others is not there, and nobody wants to hear a song at full volume all of a sudden.
        volume: f32,
    },
    Refused(Refusal),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Refusal {
    /// Another program has it alone.
    InUse,
    /// The settings of the system do not allow it.
    Forbidden,
    /// It takes none of the formats.
    NoFormat,
    Failed,
}

/// How the samples lie in the buffer of a device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Format {
    pub rate: u32,
    pub channels: u16,
    /// How many bits a sample lies in, and how many of them count.
    pub room: u16,
    pub bits: u16,
    /// Told in the old way. Some drivers for 16 bits know nothing else.
    pub plain: bool,
}
impl Format {
    pub(crate) fn frame(&self) -> usize {
        self.channels as usize * (self.room / 8) as usize
    }
    /// As a `WAVEFORMATEXTENSIBLE`, or as the `WAVEFORMATEX` at its beginning.
    pub(crate) fn wave(&self) -> [u8; 40] {
        // KSDATAFORMAT_SUBTYPE_PCM
        const PCM: [u8; 16] = [1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71];
        let mut out = [0; 40];
        let mut at = 0;
        let mut put = |bytes: &[u8]| {
            out[at..at + bytes.len()].copy_from_slice(bytes);
            at += bytes.len()
        };
        let tag: u16 = if self.plain { 1 } else { 0xfffe };
        put(&tag.to_le_bytes());
        put(&self.channels.to_le_bytes());
        put(&self.rate.to_le_bytes());
        put(&(self.rate * self.frame() as u32).to_le_bytes());
        put(&(self.frame() as u16).to_le_bytes());
        put(&self.room.to_le_bytes());
        if !self.plain {
            put(&22u16.to_le_bytes());
            put(&self.bits.to_le_bytes());
            // The first speakers in the order of the system, which begins with left and right.
            let speakers = match self.channels {
                1 => 4,
                6 => 0x3f,
                8 => 0x63f,
                n => (1u32 << n.min(18)) - 1,
            };
            put(&speakers.to_le_bytes());
            put(&PCM)
        }
        out
    }
}

/// The rates to ask for, for music of `rate`: its own, then one that needs no new samples between the old ones.
fn rates(rate: u32) -> Vec<u32> {
    // The equalizer is made for 44.1 kHz and more.
    let own = [1, 2, 4, 8].map(|n| rate.saturating_mul(n)).into_iter().filter(|r| (44_100..=384_000).contains(r));
    let mut out: Vec<u32> = Vec::new();
    for r in own.chain([48_000, 44_100, 96_000, 88_200, 192_000]) {
        if !out.contains(&r) {
            out.push(r)
        }
    }
    out
}
/// 24 bits in 32 are what most devices take and all that a sample of ours has. Not every device has more than 16.
const SAMPLES: [(u16, u16, bool); 6] = [(32, 24, false), (32, 32, false), (24, 24, false), (24, 24, true), (16, 16, false), (16, 16, true)];

fn formats(rate: u32, own_channels: u16) -> impl Iterator<Item = Format> {
    let channels: Vec<u16> = [2].into_iter().chain(Some(own_channels).filter(|c| *c != 2 && *c > 0)).collect();
    rates(rate).into_iter().flat_map(move |rate| {
        channels.clone().into_iter().flat_map(move |channels| SAMPLES.map(|(room, bits, plain)| Format { rate, channels, room, bits, plain }))
    })
}

/// Why a device could not be opened in one of its formats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Trouble {
    /// Nothing else will work either.
    Refused(Refusal),
    Format,
    Period,
    /// The buffer has to have so many frames.
    Unaligned(u32),
}
/// A device that is not open yet. Times are in units of 100 ns.
pub(crate) trait Door {
    /// Those of the mixer of the system.
    fn channels(&self) -> u16;
    /// Its usual period, and the shortest one.
    fn periods(&self) -> [i64; 2];
    fn takes(&mut self, f: &Format) -> Result<bool, Refusal>;
    /// Opens it, and tells how many frames it takes at a time.
    fn open(&mut self, f: &Format, period: i64) -> Result<u32, Trouble>;
}
/// Opens the device in the format that suits music of `rate` best.
pub(crate) fn negotiate(door: &mut impl Door, rate: u32) -> Result<(Format, u32), Refusal> {
    let [usual, least] = door.periods();
    // Twice the usual one leaves time while the computer is busy.
    let mut periods = vec![usual * 2, usual, least];
    periods.retain(|p| *p > 0);
    periods.dedup();
    let mut refusal = Refusal::NoFormat;
    for f in formats(rate, door.channels()) {
        if !door.takes(&f)? {
            continue;
        }
        refusal = Refusal::Failed;
        for period in &periods {
            let mut opened = door.open(&f, *period);
            if let Err(Trouble::Unaligned(frames)) = opened {
                opened = door.open(&f, period_of(frames, f.rate))
            }
            match opened {
                Ok(frames) => return Ok((f, frames)),
                Err(Trouble::Refused(r)) => return Err(r),
                // Some say yes to a format and mean no.
                Err(Trouble::Format) => break,
                Err(Trouble::Period | Trouble::Unaligned(_)) => {}
            }
        }
    }
    Err(refusal)
}
pub(crate) fn period_of(frames: u32, rate: u32) -> i64 {
    (frames as f64 * 1e7 / rate.max(1) as f64).round() as i64
}

/// Writes samples the way a device wants them. One that came from a file and was not changed arrives as it was there.
pub(crate) struct Encoder {
    noise: u32,
}
impl Encoder {
    pub(crate) fn new() -> Self {
        Self { noise: 0x2545_f491 }
    }
    fn random(&mut self) -> f64 {
        self.noise ^= self.noise << 13;
        self.noise ^= self.noise >> 17;
        self.noise ^= self.noise << 5;
        self.noise as f64 / u32::MAX as f64
    }
    pub(crate) fn write(&mut self, samples: &[f32], f: &Format, out: &mut Vec<u8>) {
        out.clear();
        let scale = (1u64 << (f.bits - 1)) as f64;
        // What was changed falls between two steps, and in 16 bits that is heard as a rough edge on quiet notes. A
        // little noise takes it away.
        let rough = f.bits <= 16 && samples.iter().any(|x| {
            let v = *x as f64 * scale;
            (v - v.round()).abs() > 1e-4
        });
        for x in samples {
            let mut v = if x.is_finite() { *x as f64 * scale } else { 0. };
            if rough {
                v += self.random() - self.random()
            }
            let v = v.round().clamp(-scale, scale - 1.) as i32;
            match (f.room, f.bits) {
                (16, _) => out.extend((v as i16).to_le_bytes()),
                (24, _) => out.extend(&v.to_le_bytes()[..3]),
                (_, bits) => out.extend((v << (32 - bits)).to_le_bytes()),
            }
        }
    }
}

/// Writes what comes next, whose first frame is heard after that time. `false` if it is paused.
pub(crate) type Fill = Box<dyn FnMut(&mut [f32], Option<Duration>) -> bool + Send>;

struct Voice {
    id: u64,
    fill: Fill,
    lost: Arc<AtomicBool>,
}
struct Voices {
    list: Vec<Voice>,
    /// When the device was needed last.
    since: Instant,
    /// The device is gone or given back, and nobody can come in any more.
    over: bool,
}

/// A device that is open. All that plays goes through here, as nothing else can open it a second time: the song, one
/// that fades out before it, and the preview of another one.
pub(crate) struct Hub {
    /// The output as it was asked for, and the rate of the music it was opened for.
    pub id: Option<String>,
    asked: u32,
    pub format: Format,
    frames: u32,
    /// The volume of the system as a factor, for a device that does not turn the sound down itself.
    volume: AtomicU32,
    /// Which device it is. The usual one may become another.
    device: String,
    voices: Mutex<Voices>,
    count: AtomicU64,
    thread: Mutex<Option<JoinHandle<()>>>,
}
impl Hub {
    pub(crate) fn new(id: Option<&str>, asked: u32, format: Format, frames: u32, volume: f32, device: String) -> Self {
        Self {
            id: id.map(str::to_owned),
            asked,
            format,
            frames,
            volume: AtomicU32::new(volume.to_bits()),
            device,
            voices: Mutex::new(Voices { list: Vec::new(), since: Instant::now(), over: false }),
            count: AtomicU64::new(0),
            thread: Mutex::new(None),
        }
    }
    fn voices(&self) -> MutexGuard<'_, Voices> {
        self.voices.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub(crate) fn runs_on(&self, thread: JoinHandle<()>) {
        *self.thread.lock().unwrap_or_else(|e| e.into_inner()) = Some(thread)
    }
    /// Whether music of `rate` for `id` can go in here. Then it waits for it.
    fn suits(&self, id: Option<&str>, rate: u32) -> bool {
        let mut voices = self.voices();
        // While something plays the rate stays, and what comes in is brought to it.
        let fits = self.id.as_deref() == id && !voices.over && (!voices.list.is_empty() || rate == self.asked || rate == self.format.rate);
        voices.since = Instant::now();
        fits
    }
    pub(crate) fn state(&self) -> Exclusive {
        Exclusive::Held { rate: self.format.rate, bits: self.format.bits as u32, volume: self.volume() }
    }
    fn volume(&self) -> f32 {
        f32::from_bits(self.volume.load(Ordering::Relaxed))
    }
    /// Hears of a new volume of the system. `false` when the device is given back.
    pub(crate) fn turn(&self, volume: f32) -> bool {
        self.volume.store(volume.clamp(0., 1.).to_bits(), Ordering::Relaxed);
        !self.voices().over
    }
    pub(crate) fn frames(&self) -> u32 {
        self.frames
    }
    /// How long a buffer lasts.
    fn pace(&self) -> Duration {
        Duration::from_secs_f64(self.frames as f64 / self.format.rate.max(1) as f64)
    }
    pub(crate) fn play(self: Arc<Self>, fill: Fill, lost: Arc<AtomicBool>) -> Result<Stream, String> {
        let id = self.count.fetch_add(1, Ordering::Relaxed);
        let mut voices = self.voices();
        if voices.over {
            return Err("the device was given back".into());
        }
        voices.list.push(Voice { id, fill, lost });
        drop(voices);
        Ok(Stream { hub: self, voice: id, looked: Mutex::new(Instant::now()) })
    }
    /// Gives the device back. What still plays has to look for another way.
    fn end(&self) {
        let mut voices = self.voices();
        voices.over = true;
        voices.list.iter().for_each(|v| v.lost.store(true, Ordering::Relaxed))
    }
    /// The same, and waits until it is back.
    fn close(&self) {
        self.end();
        let thread = self.thread.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(thread) = thread {
            let _ = thread.join();
        }
    }
}

/// One of those that play on the device. Dropped, it is silent.
pub(crate) struct Stream {
    hub: Arc<Hub>,
    voice: u64,
    looked: Mutex<Instant>,
}
impl Stream {
    pub(crate) fn state(&self) -> Exclusive {
        self.hub.state()
    }
    /// Whether another device became the usual one. `usual` asks for it, now and then.
    pub(crate) fn moved(&self, usual: impl FnOnce() -> Option<String>) -> bool {
        if self.hub.id.is_some() {
            return false;
        }
        let Ok(mut looked) = self.looked.lock() else { return false };
        if looked.elapsed() < Duration::from_secs(2) {
            return false;
        }
        *looked = Instant::now();
        drop(looked);
        let moved = usual().is_some_and(|id| id != self.hub.device);
        if moved {
            // It still works, and whoever asks for the usual device next would get this one again.
            self.hub.end()
        }
        moved
    }
}
impl Drop for Stream {
    fn drop(&mut self) {
        let mut voices = self.hub.voices();
        let gone = voices.list.iter().position(|v| v.id == self.voice).map(|n| voices.list.remove(n));
        voices.since = Instant::now();
        drop(voices);
        drop(gone)
    }
}

/// Takes the sound of an open device.
pub(crate) trait Sink {
    /// Waits for room and fills it. `false` when the device is gone.
    fn write(&mut self, bytes: &[u8]) -> bool;
}
/// How long the device is kept after the last sound, so that the next song goes on without a break, and in a pause,
/// after which other programs can be heard again.
#[derive(Clone, Copy)]
pub(crate) struct Keep {
    pub empty: Duration,
    pub paused: Duration,
}
pub(crate) const KEEP: Keep = Keep { empty: Duration::from_secs(2), paused: Duration::from_secs(5) };

/// Plays until nobody needs the device. `open` opens it again after a pause.
pub(crate) fn run<S: Sink>(hub: &Hub, mut sink: Option<S>, keep: Keep, mut open: impl FnMut() -> Option<S>) {
    let samples = hub.frames as usize * hub.format.channels as usize;
    let (mut mix, mut one) = (vec![0f32; samples], vec![0f32; samples]);
    let mut bytes = Vec::with_capacity(hub.frames as usize * hub.format.frame());
    let mut encoder = Encoder::new();
    // One buffer is heard while the other one is filled.
    let delay = Some(hub.pace());
    let mut heard = Instant::now();
    let mut volume = hub.volume();
    loop {
        let mut awake = false;
        {
            let mut voices = hub.voices();
            if !voices.list.is_empty() {
                voices.since = Instant::now()
            } else if voices.since.elapsed() >= keep.empty {
                voices.over = true
            }
            if voices.over {
                break;
            }
            mix.fill(0.);
            for (n, voice) in voices.list.iter_mut().enumerate() {
                if n == 0 {
                    // The only one there is stays as it is.
                    awake |= (voice.fill)(&mut mix, delay)
                } else {
                    awake |= (voice.fill)(&mut one, delay);
                    mix.iter_mut().zip(&one).for_each(|(a, b)| *a += b)
                }
            }
        }
        if awake {
            heard = Instant::now()
        } else if heard.elapsed() >= keep.paused {
            sink = None
        }
        let to = hub.volume();
        if volume != 1. || to != 1. {
            for (n, frame) in mix.chunks_exact_mut(hub.format.channels as usize).enumerate() {
                let k = volume + (to - volume) * (n + 1) as f32 / hub.frames as f32;
                frame.iter_mut().for_each(|x| *x *= k)
            }
            volume = to
        }
        encoder.write(&mix, &hub.format, &mut bytes);
        if awake && sink.is_none() {
            sink = open();
            if sink.is_none() {
                break;
            }
        }
        match &mut sink {
            Some(sink) => {
                if !sink.write(&bytes) {
                    break;
                }
            }
            None => thread::sleep(hub.pace()),
        }
    }
    drop(sink);
    hub.end()
}

/// The device that is open. There is one output, so there is never more than one of these.
static OPEN: Mutex<Option<Arc<Hub>>> = Mutex::new(None);

/// Has the device `id` alone for music of `rate`. `start` opens it, unless it is open already.
pub(crate) fn hold(id: Option<&str>, rate: u32, start: impl FnOnce() -> Result<Arc<Hub>, Refusal>) -> Result<Arc<Hub>, Refusal> {
    let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(hub) = open.take() {
        if hub.suits(id, rate) {
            return Ok(open.insert(hub).clone());
        }
        hub.close()
    }
    Ok(open.insert(start()?).clone())
}
/// Gives the device back at once, as nobody can share it before that.
pub(crate) fn let_go() {
    if let Some(hub) = OPEN.lock().unwrap_or_else(|e| e.into_inner()).take() {
        hub.close()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    const CD: Format = Format { rate: 44_100, channels: 2, room: 16, bits: 16, plain: false };

    /// A device made of answers.
    struct Dac {
        rates: &'static [u32],
        samples: &'static [(u16, u16, bool)],
        channels: u16,
        /// The frames in a buffer have to be a multiple of this.
        step: u32,
        longest: i64,
        lies: bool,
        trouble: Option<Refusal>,
        asked: Vec<(Format, i64)>,
    }
    impl Default for Dac {
        fn default() -> Self {
            Self { rates: &[44_100, 48_000, 96_000], samples: &SAMPLES, channels: 2, step: 1, longest: i64::MAX, lies: false, trouble: None, asked: Vec::new() }
        }
    }
    impl Door for Dac {
        fn channels(&self) -> u16 {
            self.channels
        }
        fn periods(&self) -> [i64; 2] {
            [100_000, 30_000]
        }
        fn takes(&mut self, f: &Format) -> Result<bool, Refusal> {
            if let Some(r @ Refusal::Forbidden) = self.trouble {
                return Err(r);
            }
            Ok(self.rates.contains(&f.rate) && self.samples.contains(&(f.room, f.bits, f.plain)) && f.channels == self.channels)
        }
        fn open(&mut self, f: &Format, period: i64) -> Result<u32, Trouble> {
            self.asked.push((*f, period));
            if let Some(r) = self.trouble {
                return Err(Trouble::Refused(r));
            }
            if self.lies && f.room == 32 {
                return Err(Trouble::Format);
            }
            if period > self.longest {
                return Err(Trouble::Period);
            }
            let frames = (period as f64 * f.rate as f64 / 1e7).round() as u32;
            let whole = frames.div_ceil(self.step) * self.step;
            if whole != frames { Err(Trouble::Unaligned(whole)) } else { Ok(frames) }
        }
    }
    fn way(mut dac: Dac, rate: u32) -> (Result<(u32, u16, u16, u32), Refusal>, usize) {
        let got = negotiate(&mut dac, rate).map(|(f, frames)| (f.rate, f.room, f.bits, frames));
        (got, dac.asked.len())
    }

    #[test]
    fn a_song_gets_its_own_rate_and_the_best_samples() {
        assert_eq!(way(Dac::default(), 44_100).0, Ok((44_100, 32, 24, 882)));
        assert_eq!(way(Dac::default(), 96_000).0, Ok((96_000, 32, 24, 1920)));
        // Twice the rate needs no new samples between the old ones, another family of rates does.
        assert_eq!(way(Dac { rates: &[48_000, 88_200], ..Dac::default() }, 44_100).0.unwrap().0, 88_200);
        assert_eq!(way(Dac { rates: &[48_000], ..Dac::default() }, 44_100).0.unwrap().0, 48_000);
        assert_eq!(way(Dac { rates: &[48_000], ..Dac::default() }, 24_000).0.unwrap().0, 48_000);
        // An old one for the telephone would do, if the equalizer did.
        assert_eq!(way(Dac { rates: &[22_050, 44_100], ..Dac::default() }, 22_050).0.unwrap().0, 44_100);
    }
    #[test]
    fn a_device_with_few_bits_works_too() {
        for plain in [false, true] {
            let samples: &'static [_] = if plain { &[(16, 16, true)] } else { &[(16, 16, false)] };
            let mut dac = Dac { samples, ..Dac::default() };
            let (f, _) = negotiate(&mut dac, 44_100).unwrap();
            assert_eq!((f.bits, f.plain), (16, plain));
        }
        assert_eq!(way(Dac { samples: &[(24, 24, false)], ..Dac::default() }, 48_000).0, Ok((48_000, 24, 24, 960)));
        let mut wide = Dac { channels: 8, ..Dac::default() };
        assert_eq!(negotiate(&mut wide, 48_000).unwrap().0.channels, 8);
    }
    #[test]
    fn a_driver_may_want_its_own_buffer() {
        let (got, tries) = way(Dac { step: 128, ..Dac::default() }, 44_100);
        assert_eq!((got, tries), (Ok((44_100, 32, 24, 896)), 2));
        assert_eq!(way(Dac { longest: 100_000, ..Dac::default() }, 48_000), (Ok((48_000, 32, 24, 480)), 2));
        // It says yes to 32 bits and then no.
        assert_eq!(way(Dac { lies: true, ..Dac::default() }, 48_000).0, Ok((48_000, 24, 24, 960)));
    }
    #[test]
    fn a_no_says_why_and_ends_the_search() {
        assert_eq!(way(Dac { trouble: Some(Refusal::InUse), ..Dac::default() }, 44_100), (Err(Refusal::InUse), 1));
        assert_eq!(way(Dac { trouble: Some(Refusal::Forbidden), ..Dac::default() }, 44_100), (Err(Refusal::Forbidden), 0));
        assert_eq!(way(Dac { rates: &[], ..Dac::default() }, 44_100).0, Err(Refusal::NoFormat));
        assert_eq!(way(Dac { longest: 1, ..Dac::default() }, 44_100).0, Err(Refusal::Failed));
    }
    #[test]
    fn a_format_is_written_as_windows_reads_it() {
        let f = Format { rate: 96_000, channels: 2, room: 32, bits: 24, plain: false };
        let w = f.wave();
        assert_eq!(w[..20], [0xfe, 0xff, 2, 0, 0, 0x77, 1, 0, 0, 0xb8, 0x0b, 0, 8, 0, 32, 0, 22, 0, 24, 0]);
        assert_eq!(w[20..28], [3, 0, 0, 0, 1, 0, 0, 0]);
        let old = Format { plain: true, ..CD }.wave();
        assert_eq!(old[..18], [1, 0, 2, 0, 0x44, 0xac, 0, 0, 0x10, 0xb1, 2, 0, 4, 0, 16, 0, 0, 0]);
    }

    fn ints(samples: &[f32], room: u16, bits: u16) -> Vec<i32> {
        let mut out = Vec::new();
        let f = Format { room, bits, ..CD };
        Encoder::new().write(samples, &f, &mut out);
        out.chunks_exact(room as usize / 8)
            .map(|b| {
                let mut whole = [0; 4];
                whole[4 - b.len()..].copy_from_slice(b);
                i32::from_le_bytes(whole) >> (32 - bits)
            })
            .collect()
    }
    #[test]
    fn every_sample_of_a_file_arrives_as_it_is() {
        let cd: Vec<i32> = (-32_768..=32_767).collect();
        let samples: Vec<f32> = cd.iter().map(|n| *n as f32 / 32_768.).collect();
        assert_eq!(ints(&samples, 16, 16), cd);
        let shifted: Vec<i32> = cd.iter().map(|n| n << 8).collect();
        assert_eq!(ints(&samples, 24, 24), shifted);
        assert_eq!(ints(&samples, 32, 24), shifted);
        let fine: Vec<i32> = (-8_388_608..8_388_608).step_by(997).collect();
        let samples: Vec<f32> = fine.iter().map(|n| *n as f32 / 8_388_608.).collect();
        assert_eq!(ints(&samples, 32, 24), fine);
        assert_eq!(ints(&samples, 24, 24), fine);
        assert_eq!(ints(&samples, 32, 32), fine.iter().map(|n| n << 8).collect::<Vec<_>>());
        // Too loud ends at the top and does not turn around.
        assert_eq!(ints(&[1.5, -1.5, 1., f32::NAN, 1e-40], 16, 16), [32_767, -32_768, 32_767, 0, 0]);
        assert_eq!(ints(&[1.5, -1.5], 32, 32), [i32::MAX, i32::MIN]);
    }
    #[test]
    fn a_quiet_tone_is_still_a_tone_in_16_bits() {
        // Half a step high. Without noise there would be nothing of it.
        let tone: Vec<f32> = (0..44_100).map(|n| (n as f32 * 0.05).sin() * 0.45 / 32_768.).collect();
        let heard = ints(&tone, 16, 16);
        let like = |v: &[i32]| v.iter().enumerate().map(|(n, x)| *x as f64 * (n as f64 * 0.05).sin()).sum::<f64>() * 2. / v.len() as f64;
        assert!((like(&heard) - 0.45).abs() < 0.05, "{}", like(&heard));
        assert!(heard.iter().all(|x| x.abs() <= 2));
        assert!(ints(&[0.; 1000], 16, 16).iter().all(|x| *x == 0), "silence stays silent");
    }

    struct Tape(mpsc::Sender<Vec<i16>>, Arc<AtomicBool>);
    impl Sink for Tape {
        fn write(&mut self, bytes: &[u8]) -> bool {
            thread::sleep(Duration::from_millis(1));
            let _ = self.0.send(bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect());
            !self.1.load(Ordering::Relaxed)
        }
    }
    struct Bench {
        hub: Arc<Hub>,
        heard: mpsc::Receiver<Vec<i16>>,
        opened: Arc<AtomicU64>,
        unplugged: Arc<AtomicBool>,
    }
    fn bench(id: Option<&str>, keep: Keep) -> Bench {
        let hub = Arc::new(Hub::new(id, 44_100, CD, 8, 1., "a".into()));
        let (tx, heard) = mpsc::channel();
        let (opened, unplugged) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicBool::new(false)));
        let (h, count, gone) = (hub.clone(), opened.clone(), unplugged.clone());
        hub.runs_on(thread::spawn(move || {
            let mut open = move || {
                count.fetch_add(1, Ordering::Relaxed);
                Some(Tape(tx.clone(), gone.clone()))
            };
            let first = open();
            run(&h, first, keep, open)
        }));
        Bench { hub, heard, opened, unplugged }
    }
    /// Counts up, one step for each frame, while `on`.
    fn counter(from: i16, on: Arc<AtomicBool>) -> Fill {
        let mut n = from;
        Box::new(move |out, _| {
            let on = on.load(Ordering::Relaxed);
            for frame in out.chunks_exact_mut(2) {
                n += on as i16;
                frame.fill(if on { n as f32 / 32_768. } else { 0. })
            }
            on
        })
    }
    const LONG: Keep = Keep { empty: Duration::from_secs(60), paused: Duration::from_secs(60) };

    #[test]
    fn two_songs_share_the_device() {
        let b = bench(None, LONG);
        let on = Arc::new(AtomicBool::new(true));
        let lost = Arc::new(AtomicBool::new(false));
        let first = b.hub.clone().play(counter(0, on.clone()), lost.clone()).unwrap();
        let alone: Vec<i16> = b.heard.iter().take(20).flatten().filter(|x| *x != 0).collect();
        assert!(alone.chunks_exact(2).zip(1..).all(|(f, n)| f == [n, n]), "each comes once and as it is: {alone:?}");
        let second = b.hub.clone().play(Box::new(|out, _| { out.fill(0.5); true }), lost.clone()).unwrap();
        assert!(b.heard.iter().take(500).flatten().any(|x| x > 16_384), "both are heard");
        drop(second);
        assert!(b.hub.suits(None, 96_000), "while one plays the rate stays");
        drop(first);
        assert!(b.hub.suits(None, 44_100) && !b.hub.suits(None, 96_000) && !b.hub.suits(Some("b"), 44_100));
        assert!(!lost.load(Ordering::Relaxed));
        b.hub.close();
        assert!(b.hub.clone().play(counter(0, on), lost).is_err(), "nobody comes in after the end");
    }
    #[test]
    fn the_volume_of_the_system_counts_without_its_mixer() {
        let b = bench(None, LONG);
        let _song = b.hub.clone().play(Box::new(|out, _| { out.fill(0.5); true }), Default::default()).unwrap();
        assert!(b.hub.turn(0.5));
        let heard: Vec<i16> = b.heard.iter().take(60).flatten().collect();
        assert!(heard.iter().all(|x| (8_190..=16_386).contains(x)) && heard.ends_with(&[8_192; 2]), "{heard:?}");
        let jump = heard.windows(2).map(|w| (w[1] - w[0]).abs()).max();
        assert!(jump < Some(1_100), "it gets there step by step");
        assert_eq!(b.hub.state(), Exclusive::Held { rate: 44_100, bits: 16, volume: 0.5 });
        b.hub.close();
        assert!(!b.hub.turn(1.))
    }
    #[test]
    fn a_long_pause_gives_the_device_back_and_loses_nothing() {
        let b = bench(None, Keep { empty: Duration::from_secs(60), paused: Duration::from_millis(30) });
        let on = Arc::new(AtomicBool::new(true));
        let _song = b.hub.clone().play(counter(0, on.clone()), Default::default()).unwrap();
        let mut heard: Vec<i16> = b.heard.iter().take(20).flatten().collect();
        on.store(false, Ordering::Relaxed);
        // It is silent for a while, and then nothing comes at all.
        while let Ok(more) = b.heard.recv_timeout(Duration::from_millis(400)) {
            heard.extend(more)
        }
        assert_eq!(b.opened.load(Ordering::Relaxed), 1);
        on.store(true, Ordering::Relaxed);
        heard.extend(b.heard.iter().take(20).flatten());
        assert_eq!(b.opened.load(Ordering::Relaxed), 2);
        let steps: Vec<i16> = heard.into_iter().filter(|x| *x != 0).step_by(2).collect();
        assert!(steps.windows(2).all(|w| w[1] == w[0] + 1), "{steps:?}");
        b.hub.close()
    }
    #[test]
    fn an_unplugged_device_is_lost_and_an_idle_one_given_back() {
        let b = bench(None, LONG);
        let lost = Arc::new(AtomicBool::new(false));
        let _song = b.hub.clone().play(counter(0, Arc::new(AtomicBool::new(true))), lost.clone()).unwrap();
        b.heard.recv().unwrap();
        b.unplugged.store(true, Ordering::Relaxed);
        let end = Instant::now() + Duration::from_secs(20);
        while !lost.load(Ordering::Relaxed) && Instant::now() < end {
            thread::sleep(Duration::from_millis(2))
        }
        assert!(lost.load(Ordering::Relaxed) && !b.hub.suits(None, 44_100));

        let b = bench(None, Keep { empty: Duration::from_millis(40), ..LONG });
        assert!(b.heard.iter().flatten().all(|x| x == 0), "silence, until it ends by itself");
        assert!(!b.hub.suits(None, 44_100));
    }
    #[test]
    fn the_music_leaves_a_device_that_is_no_longer_the_usual_one() {
        let b = bench(None, LONG);
        let song = b.hub.clone().play(counter(0, Arc::new(AtomicBool::new(true))), Default::default()).unwrap();
        let later = || *song.looked.lock().unwrap() -= Duration::from_secs(3);
        later();
        assert!(!song.moved(|| Some("a".into())) && b.hub.suits(None, 44_100));
        assert!(!song.moved(|| panic!("it was looked at just now")));
        later();
        assert!(!song.moved(|| None) && b.hub.suits(None, 44_100), "no answer says nothing");
        later();
        assert!(song.moved(|| Some("b".into())));
        assert!(!b.hub.suits(None, 44_100), "the next song would play on it again");
        b.hub.close();
        // One that was chosen stays, whatever the system does.
        let b = bench(Some("a"), LONG);
        let song = b.hub.clone().play(counter(0, Arc::new(AtomicBool::new(true))), Default::default()).unwrap();
        *song.looked.lock().unwrap() -= Duration::from_secs(3);
        assert!(!song.moved(|| Some("b".into())) && b.hub.suits(Some("a"), 44_100));
        b.hub.close()
    }
    #[test]
    fn the_device_is_opened_once_and_closed_before_another_one() {
        let mut starts = 0;
        let mut hold = |id: Option<&'static str>, rate| {
            super::hold(id, rate, || {
                starts += 1;
                let b = bench(id, LONG);
                std::mem::forget(b.heard);
                Ok(b.hub)
            })
            .unwrap()
        };
        let a = hold(Some("a"), 44_100);
        assert!(Arc::ptr_eq(&a, &hold(Some("a"), 44_100)));
        let b = hold(Some("b"), 44_100);
        assert!(a.voices().over && !b.voices().over);
        let_go();
        assert!(b.voices().over);
        assert_eq!(super::hold(None, 44_100, || Err(Refusal::InUse)).err(), Some(Refusal::InUse));
        assert_eq!(starts, 2);
    }
    #[test]
    fn the_id_of_an_output_says_that_it_is_wanted_alone() {
        assert_eq!(split(Some(&exclusive_id(Some("wasapi:{0}")))), (true, Some("wasapi:{0}")));
        assert_eq!(split(Some(&exclusive_id(None))), (true, None));
        assert_eq!((split(Some("wasapi:{0}")), split(None)), ((false, Some("wasapi:{0}")), (false, None)));
    }
}
