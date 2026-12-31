use crate::alike::Leap;
use crate::away;
use crate::exclusive::{self, Exclusive};
use crate::eq::{EqRuntime, EqShared, EQ_BANDS};
use crate::leap::Leaper;
use crate::mix::{Blend, Blender, Phrase, Tempo};
use crate::outputs::Sink;
#[cfg(target_os = "linux")]
use crate::pulse;
use crate::pitch::Pitch;
use crate::voice::{Sides, Voice};
use crate::speed::{Between, Way, SIDE};
use crate::speech::Stretch;
#[cfg(windows)]
use crate::wasapi;
use crate::StreamDecoder;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
#[cfg(target_os = "linux")]
use std::collections::HashSet;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const FADE_SECS: f32 = 0.12;
/// How long the loudness of a song takes from nothing to its own. It changes while the song plays, and
/// nobody should notice.
const LEVEL_SECS: f32 = 1.;

/// What the samples are multiplied by at this place of the slider. Ears hear loudness by its order of
/// magnitude, so a slider that multiplies directly does nearly everything at its lower end. As in
/// Spotify's app for the desktop, all of it are 50 dB: at 0.3, 0.2 and 0.1 that turns the sound down by
/// 35, 40 and 45 dB.
fn amplitude(slider: f32) -> f32 {
    if slider > 0. { 10f32.powf(2.5 * (slider.min(1.) - 1.)) } else { 0. }
}

/// How one output channel takes samples of a source frame. Stereo music sent to a multi-channel
/// device is spread over its speakers, with no right-channel signal in the subwoofer and a balanced
/// center mix; a mono device hears both sides instead of the left alone.
#[derive(Clone, Copy)]
enum Tap {
    Silent,
    One(usize, f32),
    Two(usize, f32, usize, f32),
    Surround(usize),
    SurroundMono,
}

impl Tap {
    fn sample(self, source: impl Fn(usize) -> f32) -> f32 {
        // Use the same 5.1 order as the upmix. Leave out LFE and reserve
        // headroom for a full-scale center and surround on each side.
        let side = |i: usize| {
            let gain = std::f32::consts::FRAC_1_SQRT_2;
            (source(i) + gain * (source(2) + source(4 + i))) / (1. + 2. * gain)
        };
        match self {
            Self::Surround(i) => side(i),
            Self::SurroundMono => 0.5 * (side(0) + side(1)),
            Self::Silent => 0.,
            Self::One(c, gain) => source(c) * gain,
            Self::Two(a, ga, b, gb) => source(a) * ga + source(b) * gb,
        }
    }
}

fn output_taps(src: usize, dst: usize) -> Vec<Tap> {
    let src = src.max(1);
    let dst = dst.max(1);
    match (src, dst) {
        (6, 2) => return vec![Tap::Surround(0), Tap::Surround(1)],
        (6, 1) => return vec![Tap::SurroundMono],
        _ => {}
    }
    if src == dst || src > 2 {
        return (0..dst).map(|c| Tap::One(c % src, 1.)).collect();
    }
    const S: f32 = std::f32::consts::FRAC_1_SQRT_2;
    let one = |c: usize, g: f32| Tap::One(c, g);
    let left = |g: f32| one(0, g);
    let right = |g: f32| one(1, g);
    let center = Tap::Two(0, 0.5, 1, 0.5);
    if src == 1 {
        return (0..dst)
            .map(|c| {
                if matches!(dst, 6..=8) && c == 3 {
                    Tap::Silent
                } else if dst >= 3 && c >= 2 && !matches!(dst, 4 | 5) {
                    one(0, S)
                } else {
                    one(0, 1.)
                }
            })
            .collect();
    }
    match dst {
        1 => vec![Tap::Two(0, 0.5, 1, 0.5)],
        2 => vec![left(1.), right(1.)],
        3 => vec![left(1.), right(1.), center],
        4 => vec![left(1.), right(1.), left(S), right(S)],
        5 => vec![left(1.), right(1.), center, left(S), right(S)],
        6 => vec![left(1.), right(1.), center, Tap::Silent, left(S), right(S)],
        7 => vec![left(1.), right(1.), center, Tap::Silent, center, left(S), right(S)],
        8 => vec![left(1.), right(1.), center, Tap::Silent, left(S), right(S), left(S), right(S)],
        _ => {
            let mut out: Vec<Tap> = (0..dst)
                .map(|c| match c {
                    0 => left(1.),
                    1 => right(1.),
                    2 => center,
                    3 => Tap::Silent,
                    c if c % 2 == 0 => left(S),
                    _ => right(S),
                })
                .collect();
            out.truncate(dst);
            out
        }
    }
}

/// On Windows cpal starts the output thread at normal priority unless its `realtime` feature is
/// on. Register it with MMCSS so heavy CPU or disk load cannot starve the callback.
#[cfg(target_os = "windows")]
pub(crate) mod mmcss {
    use std::ffi::c_void;

    #[link(name = "avrt")]
    extern "system" {
        fn AvSetMmThreadCharacteristicsW(task_name: *const u16, task_index: *mut u32) -> *mut c_void;
        fn AvSetMmThreadPriority(handle: *mut c_void, priority: i32) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThread() -> *mut c_void;
        fn SetThreadPriority(thread: *mut c_void, priority: i32) -> i32;
    }

    const PRO_AUDIO: [u16; 10] = [
        b'P' as u16, b'r' as u16, b'o' as u16, b' ' as u16, b'A' as u16,
        b'u' as u16, b'd' as u16, b'i' as u16, b'o' as u16, 0,
    ];
    const AUDIO: [u16; 6] = [b'A' as u16, b'u' as u16, b'd' as u16, b'i' as u16, b'o' as u16, 0];

    fn register(task: &[u16]) -> *mut c_void {
        let mut index = 0u32;
        unsafe { AvSetMmThreadCharacteristicsW(task.as_ptr(), &mut index) }
    }

    /// Callback-thread MMCSS registration. "Pro Audio" puts the callback in the
    /// High scheduling category above foreground games; "Audio" is the fallback.
    pub struct Boost {
        handle: *mut c_void,
        attempts: u32,
    }
    // The handle is only touched on the callback thread owning this Boost.
    unsafe impl Send for Boost {}

    impl Boost {
        pub fn new() -> Self {
            Self { handle: std::ptr::null_mut(), attempts: 0 }
        }

        pub fn ensure(&mut self) {
            if !self.handle.is_null() || self.attempts >= 64 {
                return;
            }
            self.attempts += 1;
            let mut handle = register(&PRO_AUDIO);
            if handle.is_null() {
                handle = register(&AUDIO);
            }
            if !handle.is_null() {
                self.handle = handle;
                // AVRT_PRIORITY_CRITICAL keeps the callback above ordinary work.
                unsafe { AvSetMmThreadPriority(handle, 2); }
            }
        }
    }

    /// Decode/resample worker: keep it ahead of ordinary background load. Its
    /// MMCSS registration lasts for the worker thread's lifetime.
    pub fn boost_stream_worker() {
        let handle = register(&AUDIO);
        if handle.is_null() {
            unsafe { SetThreadPriority(GetCurrentThread(), 2); } // THREAD_PRIORITY_HIGHEST
        } else {
            unsafe { AvSetMmThreadPriority(handle, 2); }
        }
    }
}

/// Hides a cut in the sound, as after a seek or when the decoder was late: what was heard last dies
/// away while the rest fades in from silence. A jump between the two would click.
struct Splice {
    last: Vec<f32>,
    rest: Vec<f32>,
    decay: f32,
}
impl Splice {
    fn new(channels: usize, rate: u32) -> Self {
        let silence = vec![0.; channels];
        let decay = (-1. / (0.004 * rate.max(1) as f32)).exp();
        Self { last: silence.clone(), rest: silence, decay }
    }
    fn cut(&mut self) {
        self.rest.copy_from_slice(&self.last)
    }
    /// Cancel only the discontinuity at a live edit, without ducking the music.
    fn join(&mut self, frame: &[f32]) {
        for ((rest, last), x) in self.rest.iter_mut().zip(&self.last).zip(frame) {
            *rest = last - x;
        }
    }
    fn frame(&mut self, frame: &mut [f32]) {
        for ((x, rest), last) in frame.iter_mut().zip(&mut self.rest).zip(&mut self.last) {
            *x += *rest;
            *rest *= self.decay;
            *last = *x
        }
    }
    /// Nothing to play, so only what still dies away.
    fn silence(&mut self, output: &mut [f32]) {
        output.fill(0.);
        output.chunks_exact_mut(self.last.len()).for_each(|frame| self.frame(frame))
    }
}

/// A part of a song that is played over and over, in frames of the output.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Round {
    from: u64,
    to: u64,
}
impl Round {
    /// Where in the song it is after `at` frames without a jump back.
    fn place(self, at: u64) -> u64 {
        if at < self.to { at } else { self.from + (at - self.from) % (self.to - self.from) }
    }
}

/// Which frame of the song is heard now. The output takes frames long before their turn, on Windows
/// 100 ms, and lyrics would run ahead of the voice by as much.
#[derive(Clone, Copy, Default)]
struct Heard {
    /// The frame after the last one the output has, and when its turn is. Without a time it is now.
    end: u64,
    at: Option<Instant>,
    /// The song goes on from here after a seek, or begins here. What was before it is still heard for
    /// a moment and does not count.
    from: u64,
    /// Before that time it is still at another place, which it jumped from.
    before: Option<(f64, Instant)>,
    /// How much faster than the clock it goes on. 0 for a song, 1 for a podcast at twice its speed.
    faster: f64,
    /// All of this counts on when the part begins again.
    round: Option<Round>,
}
impl Heard {
    fn new(from: u64) -> Self {
        Self { end: from, from, ..Self::default() }
    }
    /// The output took `frames` at `now`, and the first of them is heard after `delay`.
    fn took(&mut self, end: u64, frames: usize, now: Instant, delay: Option<Duration>, rate: u32) {
        if end < self.end {
            self.from = end
        }
        self.end = end;
        self.at = delay.map(|d| now + d.min(Duration::from_secs(2)) + Duration::from_secs_f64(frames as f64 / rate.max(1) as f64));
    }
    /// In what the output took last, `since` frames before its end, the song went on `by` frames further on.
    fn leapt(&mut self, since: u64, by: f64, rate: u32) {
        self.from = self.end.saturating_sub((since as f64 * (1. + self.faster)) as u64);
        self.before = self.at.and_then(|at| at.checked_sub(Duration::from_secs_f64(since as f64 / rate.max(1) as f64))).map(|at| (self.from as f64 - by, at))
    }
    fn frame(&self, now: Instant, rate: u32) -> u64 {
        if let Some((place, at)) = self.before.filter(|b| now < b.1) {
            return (place - at.duration_since(now).as_secs_f64() * rate as f64 * (1. + self.faster)).max(0.) as u64;
        }
        let left = self.at.map_or(0., |at| at.saturating_duration_since(now).as_secs_f64() * rate as f64);
        self.end.saturating_sub((left * (1. + self.faster)) as u64).max(self.from)
    }
}

pub struct Player {
    inner: PlayerInner,
    lost: Arc<AtomicBool>,
    /// The stream stands still, see [`Self::let_go`].
    let_go: AtomicBool,
    pub(crate) sink: Option<Sink>,
    exclusive: Option<Exclusive>,
}

enum PlayerInner {
    Full(FullInner),
    Stream(StreamInner),
}

struct FullInner {
    stream: Stream,
    out_rate: u32,
    src_frames: u64,
    src_rate: u32,
    position: Arc<AtomicU64>,
    heard: Arc<Mutex<Heard>>,
    playing: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
    volume: Arc<AtomicU32>,
    gain: Arc<AtomicU32>,
    eq: Arc<EqShared>,
}

/// Fixed-capacity ring for decoded samples. Reading never shifts the rest of
/// the queue, keeping the audio callback O(chunk) and allocation-free.
struct SampleRing {
    data: Vec<f32>,
    head: usize,
    len: usize,
}
impl SampleRing {
    fn with_capacity(capacity: usize) -> Self {
        Self {
            data: vec![0.; capacity.max(1)],
            head: 0,
            len: 0,
        }
    }
    fn len(&self) -> usize {
        self.len
    }
    fn is_empty(&self) -> bool {
        self.len == 0
    }
    fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
    }
    fn push(&mut self, samples: &[f32]) {
        let cap = self.data.len();
        let n = samples.len().min(cap - self.len);
        if n == 0 {
            return;
        }
        let start = (self.head + self.len) % cap;
        let first = (cap - start).min(n);
        self.data[start..start + first].copy_from_slice(&samples[..first]);
        let rest = n - first;
        if rest > 0 {
            self.data[..rest].copy_from_slice(&samples[first..first + rest]);
        }
        self.len += n;
    }
    fn take(&mut self, out: &mut [f32]) -> usize {
        let cap = self.data.len();
        let n = out.len().min(self.len);
        if n == 0 {
            return 0;
        }
        let first = (cap - self.head).min(n);
        out[..first].copy_from_slice(&self.data[self.head..self.head + first]);
        let rest = n - first;
        if rest > 0 {
            out[first..first + rest].copy_from_slice(&self.data[..rest]);
        }
        self.head = (self.head + n) % cap;
        self.len -= n;
        n
    }
}

/// What is done to a song on its way from the decoder.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Turn {
    /// How many semitones higher it is played.
    shift: f32,
    /// How much of the voice is taken away.
    voice: f32,
}

/// A jump that comes after so many frames, and goes so far.
#[derive(Clone, Copy)]
struct Ahead {
    at: u64,
    by: f64,
    /// It is one of the plan, and not of another one that was replaced.
    counts: bool,
}

struct StreamQueue {
    samples: SampleRing,
    eof: bool,
    error: Option<String>,
    generation: u64,
    tempo: Tempo,
    /// How fast this one is played wherever it goes on from, and what becomes of its pitch.
    pace: f32,
    way: Way,
    round: Option<Round>,
    /// Frames since `tempo` began.
    played: u64,
    turn: Turn,
    /// What the samples are to be multiplied by, and what they are multiplied by now.
    gain: f32,
    level: f32,
    level_step: f32,
    /// While a seek for a live timing edit is decoding, keep the old audio audible.
    retiming: bool,
    joined: bool,
    /// The jumps inside the song, and how many of them were played.
    plan: Arc<Vec<Leap>>,
    taken: usize,
    /// Those that are in `samples` already.
    ahead: VecDeque<Ahead>,
    /// After how many frames there was one, and how far it went.
    leapt: Option<(u64, f64)>,
    /// Dry audio from the start of the overlap. Owned by the outgoing song so
    /// its worker can rebuild it after a drag and release it after handover.
    phrase: Option<Phrase>,
    rebuild: Option<(u64, u64)>,
    stop: bool,
}
impl StreamQueue {
    /// The frame of the song that is taken next.
    fn now(&self) -> u64 {
        let at = self.tempo.position(self.played) as u64;
        self.round.map_or(at, |r| r.place(at))
    }
    fn cue(&mut self, tempo: Tempo, live: bool) {
        self.retiming = live;
        self.rebuild = None;
        if !self.retiming {
            self.samples.clear();
        }
        self.tempo = tempo;
        self.played = 0;
        (self.plan, self.taken, self.leapt) = (Arc::default(), 0, None);
        self.ahead.clear();
        self.eof = false;
        self.error = None;
        self.generation = self.generation.wrapping_add(1);
    }
    /// Playing on from there.
    fn tempo_at(&self, from: u64) -> Tempo {
        Tempo::steady(from, self.pace, self.way)
    }
    /// Goes over to the pace a song should have. Until the decoder is there, the old one is heard, so
    /// this waits for enough of it: a slider that moves would get ahead of every decoder.
    fn follow_pace(&mut self) {
        let enough = self.eof || self.samples.len() >= self.samples.data.len() / 5;
        let done = self.tempo.rest() == self.pace && (self.tempo.way == self.way || self.pace == 1.);
        if self.way == Way::Speech || self.retiming || done || !enough || self.samples.is_empty() {
            return;
        }
        let mut tempo = self.tempo.turned(self.played, self.pace, self.way);
        tempo.from = self.round.map_or(tempo.from, |r| r.place(tempo.from));
        self.cue(tempo, true)
    }
    /// Takes these jumps from here on, or adds them to the ones it has.
    fn set_leaps(&mut self, leaps: &[Leap], more: bool) {
        if more {
            return Arc::make_mut(&mut self.plan).extend_from_slice(leaps);
        }
        // What goes around does not jump anywhere else.
        if self.plan.is_empty() && leaps.is_empty() || self.eof && self.samples.is_empty() || self.round.is_some() {
            return;
        }
        (self.plan, self.taken) = (Arc::new(leaps.to_vec()), 0);
        self.ahead.iter_mut().for_each(|a| a.counts = false);
        self.retiming = !self.samples.is_empty();
        self.eof = false;
        self.error = None;
        self.generation = self.generation.wrapping_add(1);
    }
    /// Moves on past the jumps that were played.
    fn pass_leaps(&mut self) {
        while let Some(a) = self.ahead.pop_front_if(|a| a.at <= self.played) {
            self.tempo.moved += a.by;
            self.taken += a.counts as usize;
            self.leapt = Some((a.at, a.by))
        }
    }
    /// Goes on in another key or without the voice from here. Until the decoder is there, the old sound is heard.
    fn retune(&mut self, turn: Turn) {
        if std::mem::replace(&mut self.turn, turn) == turn || self.eof && self.samples.is_empty() {
            return;
        }
        self.retiming = !self.samples.is_empty();
        self.eof = false;
        self.error = None;
        self.generation = self.generation.wrapping_add(1);
    }
    /// Brings what was taken out to the loudness of the other songs.
    #[inline]
    fn even_out(&mut self, out: &mut [f32], channels: usize) {
        if self.level == self.gain {
            if self.level != 1. {
                out.iter_mut().for_each(|x| *x *= self.level)
            }
            return;
        }
        for frame in out.chunks_exact_mut(channels) {
            self.level += (self.gain - self.level).clamp(-self.level_step, self.level_step);
            frame.iter_mut().for_each(|x| *x *= self.level)
        }
    }
    /// The decoder has to catch up. At the end of a song there is nothing to wait for.
    fn is_late(&self) -> bool {
        self.samples.is_empty() && !self.eof
    }
    /// Enough is there to start a blend.
    fn is_ready(&self) -> bool {
        self.error.is_none()
            && (self.samples.len() >= self.samples.data.len() / 4 || self.eof && !self.samples.is_empty())
    }
}

/// A song on its way to the output. Its decoder thread is the last to let go of it, so the callback
/// never has to free one.
struct Song {
    queue: Mutex<StreamQueue>,
    wake: Condvar,
    duration_ms: u64,
    /// Whether there is anything beside the middle. Only looked at when that is to go.
    sides: Arc<Sides>,
}
impl Song {
    /// Two seconds of room.
    fn new(rate: u32, channels: usize, duration_ms: u64, turn: Turn) -> Self {
        Self {
            queue: Mutex::new(StreamQueue {
                samples: SampleRing::with_capacity((rate as usize * 2).max(1) * channels),
                eof: false,
                error: None,
                generation: 0,
                tempo: Tempo::normal(0),
                pace: 1.,
                way: Way::Music,
                round: None,
                played: 0,
                turn,
                gain: 1.,
                level: 1.,
                level_step: 1. / (LEVEL_SECS * rate.max(1) as f32),
                retiming: false,
                joined: false,
                plan: Arc::default(),
                taken: 0,
                ahead: VecDeque::new(),
                leapt: None,
                phrase: None,
                rebuild: None,
                stop: false,
            }),
            wake: Condvar::new(),
            duration_ms,
            sides: Default::default(),
        }
    }
    /// The song that `reader` reads.
    fn of(reader: &StreamDecoder, rate: u32, channels: usize, duration_ms: u64) -> Self {
        let mut song = Self::new(rate, channels, duration_ms, Turn { shift: reader.shift, voice: reader.voice });
        if let Ok(q) = song.queue.get_mut() {
            (q.gain, q.level) = (reader.gain, reader.gain);
            (q.pace, q.way, q.tempo) = (reader.pace, reader.way, Tempo::steady(0, reader.pace, reader.way));
            // One that goes like a record looks at frames on both sides, also of the first one.
            q.generation = q.tempo.is_record() as u64
        }
        song
    }
    fn take(&self, q: &mut StreamQueue, out: &mut [f32], channels: usize) -> usize {
        let low = q.samples.data.len() * 3 / 4;
        let before = q.samples.len();
        let count = q.samples.take(out);
        q.played += (count / channels) as u64;
        q.pass_leaps();
        if before > low && q.samples.len() <= low {
            self.wake.notify_one();
        }
        count
    }
    /// Speech keeps its own.
    fn set_tempo(&self, pace: f32, way: Way) {
        if let Ok(mut q) = self.queue.lock() {
            if q.way != Way::Speech {
                (q.pace, q.way) = (pace, way);
                q.follow_pace();
                self.wake.notify_one();
            }
        }
    }
    fn stop(&self) {
        if let Ok(mut q) = self.queue.lock() {
            q.stop = true;
            self.wake.notify_one();
        }
    }
}

/// The song that is mixed in next. Counted in frames of the output.
struct Next {
    song: Arc<Song>,
    /// As it was asked for, and as it is with the outgoing song at its pace.
    planned: Blend,
    blend: Blend,
    /// The paces of both songs that it was made for, and whether their pitch follows them.
    paces: [f32; 2],
    leave: u64,
    length: u64,
    /// Frames of the blend that were played. 0 while it has not begun.
    at: u64,
    /// An audition may start directly on the first blended frame.
    wait_for_input: bool,
    /// Keep both clocks advancing while "No transition" is still a draft.
    bypassed: bool,
    /// The echo already keeps what comes before.
    heard: bool,
}

/// What the callback plays.
struct Mix {
    channels: usize,
    song: Arc<Song>,
    next: Option<Next>,
    /// Counts the times a blend handed over to the incoming song.
    handovers: u64,
    /// Counts the seeks.
    cuts: u64,
    /// Changes to the sounding transition, distinct from a transport seek.
    edits: u64,
    reset_filters: bool,
}
impl Mix {
    fn new(song: Arc<Song>, channels: usize) -> Self {
        Self { channels, song, next: None, handovers: 0, cuts: 0, edits: 0, reset_filters: false }
    }
    fn is_mixing(&self) -> bool {
        self.next.as_ref().is_some_and(|next| next.at > 0)
    }
    /// The song a listener would name: the incoming one as soon as it starts playing over the
    /// outgoing one, while the tail of the outgoing one still sounds underneath.
    fn shown(&self) -> &Arc<Song> {
        match &self.next {
            Some(next) if next.at > 0 => &next.song,
            _ => &self.song,
        }
    }
    fn position(&self) -> u64 {
        self.shown().queue.lock().map_or(0, |q| q.tempo.position(q.played) as u64)
    }
    /// Whether the song jumped in the last `frames`: how many of them came after that, and how far it went.
    fn leapt(&self, frames: u64) -> Option<(u64, f64)> {
        self.shown().queue.lock().ok().and_then(|q| q.leapt.map(|(at, by)| (q.played - at, by)).filter(|l| l.0 < frames))
    }
    /// How much of the song goes by in a frame of the output.
    fn speed(&self) -> f64 {
        self.shown().queue.lock().map_or(1., |q| q.tempo.speed(q.played))
    }
    /// Level, key and speed of the song that is heard, and how much of the voice it misses.
    fn treated(&self) -> [f32; 4] {
        let song = self.shown();
        song.queue.lock().map_or([1., 0., 1., 0.], |q| [q.level, q.turn.shift, q.tempo.speed(q.played) as f32, if song.sides.are_one() { 0. } else { q.turn.voice }])
    }
    fn is_over(&self) -> bool {
        !self.is_mixing() && self.song.queue.lock().is_ok_and(|q| q.eof && q.samples.is_empty())
    }
    /// Writes what comes next. Returns less than asked when a decoder is late or the music is over.
    fn fill(&mut self, out: &mut [f32], blender: &mut Blender) -> usize {
        if std::mem::take(&mut self.reset_filters) {
            blender.reset_filters();
        }
        let channels = self.channels;
        let mut done = 0;
        while done < out.len() {
            let out = &mut out[done..];
            let mut count = out.len();
            let Ok(mut q) = self.song.queue.lock() else { break };
            if std::mem::take(&mut q.joined) {
                self.edits += 1;
            }
            if let Some(next) = &mut self.next {
                let Ok(mut n) = next.song.queue.lock() else { break };
                if std::mem::take(&mut n.joined) {
                    self.edits += 1;
                }
                let past = q.tempo.position(q.played) - next.leave as f64;
                if next.at == 0 && next.wait_for_input && past >= 0. && !n.is_ready() {
                    break;
                }
                // After a seek to somewhere behind it, the chance is gone.
                if next.at > 0 || (0. ..2.).contains(&past) && n.is_ready() {
                    if next.at == 0 {
                        blender.begin(next.heard);
                    }
                    let before = next.at;
                    for frame in out.chunks_exact_mut(channels).take((next.length - before) as usize) {
                        // One that waits alone would lose the beat of the other.
                        if q.is_late() || n.is_late() {
                            break;
                        }
                        let left = self.song.take(&mut q, &mut blender.from, channels);
                        if left == 0 {
                            blender.die_away(true);
                        }
                        let came = next.song.take(&mut n, &mut blender.to, channels);
                        if came == 0 {
                            blender.die_away(false);
                        }
                        let looped = q.phrase.as_mut().is_some_and(|phrase| phrase.apply(&next.blend, next.at, next.length, &mut blender.from));
                        // One that is over fades from what it had, which was evened out already.
                        if left > 0 || looped {
                            q.even_out(&mut blender.from, channels)
                        }
                        if came > 0 {
                            n.even_out(&mut blender.to, channels)
                        }
                        blender.mix(&next.blend, next.at, next.length, frame);
                        if next.bypassed {
                            for (out, x) in frame.iter_mut().zip(&blender.to) {
                                *out = *x
                            }
                        }
                        next.at += 1;
                    }
                    self.handovers += (before == 0 && next.at > 0) as u64;
                    done += (next.at - before) as usize * channels;
                    if next.at == before {
                        break;
                    }
                    if next.at == next.length {
                        drop((q, n));
                        let song = self.next.take().map(|next| next.song);
                        if let Some(song) = song {
                            std::mem::replace(&mut self.song, song).stop();
                        }
                    }
                    continue;
                }
                if past < 0. {
                    count = q.tempo.frames_until(q.played, next.leave as f64, count / channels) * channels;
                }
            }
            let got = self.song.take(&mut q, &mut out[..count], channels);
            if got == 0 {
                break;
            }
            q.even_out(&mut out[..got], channels);
            if let Some(next) = self.next.as_mut().filter(|next| next.blend.tail) {
                blender.hear(&out[..got], channels, !std::mem::replace(&mut next.heard, true))
            }
            done += got;
        }
        done
    }
    /// Goes on with the shown song at another place. That ends a blend, and one to come stays.
    fn seek(&mut self, target: u64) -> Result<(), String> {
        self.cuts += 1;
        if let Some(next) = self.next.take_if(|next| next.at > 0) {
            std::mem::replace(&mut self.song, next.song).stop();
        }
        let mut q = self.song.queue.lock().map_err(|_| "audio queue unavailable")?;
        let tempo = q.tempo_at(target);
        q.cue(tempo, false);
        self.song.wake.notify_one();
        Ok(())
    }
    /// Plays speech from the same place at another speed. `false` while two songs sound.
    fn set_pace(&mut self, pace: f32) -> bool {
        if self.is_mixing() {
            return false;
        }
        let Ok(mut q) = self.song.queue.lock() else { return false };
        (q.way, q.pace) = (Way::Speech, pace);
        if q.tempo.rest() != pace {
            let tempo = q.tempo_at(q.now());
            q.cue(tempo, false);
            self.cuts += 1;
            self.song.wake.notify_one()
        }
        true
    }
    /// Plays a part over and over, or goes on after it. `false` while two songs sound.
    fn go_around(&mut self, round: Option<Round>) -> bool {
        if self.is_mixing() {
            return false;
        }
        let Ok(mut q) = self.song.queue.lock() else { return false };
        let at = q.now();
        if std::mem::replace(&mut q.round, round) != round && !(q.eof && q.samples.is_empty()) {
            let (tempo, live) = (q.tempo_at(at), !q.samples.is_empty());
            q.cue(tempo, live);
            self.song.wake.notify_one()
        }
        true
    }
    fn round(&self) -> Option<Round> {
        self.shown().queue.lock().ok()?.round
    }
}

struct StreamShared {
    mix: Mutex<Mix>,
    /// The callback never waits for it.
    heard: Mutex<Heard>,
    handovers: AtomicU64,
    mixing: AtomicBool,
    playing: AtomicBool,
    finished: AtomicBool,
    volume: AtomicU32,
    gain: AtomicU32,
    /// How much louder each frame is while the music comes back slowly, or 0.
    rise: AtomicU32,
    eq: Arc<EqShared>,
}

struct StreamInner {
    stream: Stream,
    shared: Arc<StreamShared>,
    out_rate: u32,
    seen_handovers: AtomicU64,
}

impl StreamInner {
    fn plan_blend(&self, mix: &mut Mix, blend: Blend, audition: bool) -> bool {
        let Mix { song, next, edits, reset_filters, channels, .. } = mix;
        let Some(next) = next else { return false };
        let Some(planned) = blend.fit(song.duration_ms, next.song.duration_ms) else { return false };
        let paces = [&*song, &next.song].map(|s| s.queue.lock().map_or(1., |q| q.pace));
        let blend = planned.paced(paces[0]);
        let rate = self.out_rate;
        let frames = |ms: u64| ms * u64::from(rate) / 1000;
        let length = frames(blend.length_ms);
        let leave = frames(blend.leave_ms);
        let old = next.blend;
        let live = next.at > 0;
        // Keep elapsed beats when possible. A shorter transition may already
        // have passed that beat; in that case preserve the playhead fraction.
        let at = if next.at >= length {
            (next.at * length / next.length).clamp(1, length - 1)
        } else {
            next.at
        };
        let (way, before) = next.song.queue.lock().map_or_else(|_| Default::default(), |q| (q.way, q.tempo.way));
        let entering = |from: u64| Tempo::entering(from, &blend, paces, way, length - at, rate);
        let first = entering(0);
        let move_a = live && (next.leave != leave || at != next.at);
        next.wait_for_input |= audition;
        let move_b = old.enter_ms != blend.enter_ms || old.speed != blend.speed || at != next.at || next.paces != paces || first.way != before
            || paces[0] != paces[1] && old.is_synced() != blend.is_synced()
            || (!first.is_steady() && (next.length != length || next.bypassed));
        let period = (u64::from(blend.loop_ms) * u64::from(rate) + 500) / 1000;
        let looping = period > 0 && period < length;
        if move_a || (!live && audition) || looping {
            let Ok(mut q) = song.queue.lock() else { return false };
            let missing = looping && q.rebuild.map_or_else(
                || q.phrase.as_ref().is_none_or(|p| p.frames(*channels) < period),
                |(_, n)| n < period,
            );
            if move_a || (!live && audition) || (live && missing) {
                let tempo = q.tempo_at(leave + (at as f64 * paces[0] as f64).round() as u64);
                q.cue(tempo, live);
                if live && looping {
                    q.rebuild = Some((leave, period));
                } else if live {
                    q.phrase = None;
                }
                song.wake.notify_one();
            }
            if missing && !live {
                q.phrase = Some(Phrase::new(rate, *channels, period));
            }
        }
        if move_b {
            let Ok(mut n) = next.song.queue.lock() else { return false };
            let enter = frames(blend.enter_ms) + (at as f64 * first.speed(0)).round() as u64;
            n.cue(entering(enter), live);
            if live {
                // Publish the new offset together with its new origin, even
                // when several edits arrive between two callback buffers.
                if let Ok(mut heard) = self.shared.heard.lock() {
                    (heard.end, heard.from) = (enter, 0)
                }
            }
            next.song.wake.notify_one();
        }
        *reset_filters |= old.filter != blend.filter || old.eq != blend.eq;
        next.bypassed = false;
        (next.planned, next.blend, next.paces) = (planned, blend, paces);
        next.leave = leave;
        next.length = length;
        next.at = at;
        if live || audition {
            *edits += 1;
        }
        true
    }
}

impl Drop for StreamInner {
    fn drop(&mut self) {
        if let Ok(mix) = self.shared.mix.lock() {
            mix.song.stop();
            if let Some(next) = &mix.next {
                next.song.stop();
            }
        }
    }
}

/// A decoder on its way to a place in a song.
struct Start {
    packet: Result<bool, String>,
    voice: Option<Voice>,
    /// Moves what comes from there into another key.
    pitch: Option<Pitch>,
    /// Frames before that place. Both need them, and nobody hears them.
    lead: u64,
    /// The frame of the song that the decoder has next, counted by its own rate.
    next: u64,
    /// Frames of the decoder that come before all of this, for what looks to both sides.
    back: usize,
}
impl Start {
    /// `tempo` is `played` frames old at `from`, and `side` frames before that are needed as well.
    #[allow(clippy::too_many_arguments)]
    fn new(reader: &mut Leaper, from: u64, tempo: Tempo, played: u64, side: usize, turn: Turn, (rate, channels): (u32, usize), sides: &Arc<Sides>) -> Self {
        // Speech gets its speed after all of this.
        let tempo = if tempo.way == Way::Speech { Tempo::normal(tempo.from) } else { tempo };
        let (speed, bend) = (tempo.speed(played), tempo.bend(played));
        let pitch = if turn.shift == 0. && tempo.is_plain() { 0 } else { Pitch::lead(rate).min((from as f64 / speed) as u64) };
        let from = from - (pitch as f64 * speed) as u64;
        // Without two sides nothing takes these frames away again, and they would be heard.
        let voice = if turn.voice == 0. || reader.channels != 2 || channels < 2 { 0 } else { Voice::lead(rate).min((from as f64 / bend) as u64) };
        let from = from - (voice as f64 * bend) as u64;
        let next = from.saturating_mul(reader.rate as u64) / rate as u64;
        let back = next.min(side as u64);
        let next = next - back;
        let lead = voice + (pitch as f64 * tempo.pace(played)).round() as u64;
        Self { packet: reader.seek(next), lead, next, back: back as usize, ..Self::here(reader.channels, tempo, played, turn, (rate, channels), [voice, pitch], sides) }
    }
    /// Without a move of the decoder, which has so many channels.
    fn here(from: usize, tempo: Tempo, played: u64, turn: Turn, (rate, channels): (u32, usize), [voice, pitch]: [u64; 2], sides: &Arc<Sides>) -> Self {
        // One channel is all middle, and more than two have a place of their own for the voice.
        let two = from == 2 && channels > 1;
        if !two {
            sides.set(false)
        }
        let moved = turn.shift != 0. || !tempo.is_plain();
        Self {
            packet: Ok(true),
            voice: (turn.voice != 0. && two).then(|| Voice::new(turn.voice, rate, voice as usize, sides.clone())),
            pitch: moved.then(|| Pitch::new(turn.shift, rate, from.min(channels), pitch as usize).paced(tempo, played)),
            lead: 0,
            next: 0,
            back: 0,
        }
    }
    /// Frames that wait to go on from here.
    fn ready(&self) -> usize {
        match (&self.pitch, &self.voice) {
            (Some(p), _) => p.ready(),
            (None, Some(v)) => v.ready(),
            _ => 0,
        }
    }
}

fn run_stream_producer(
    reader: StreamDecoder,
    song: Arc<Song>,
    out_rate: u32,
    out_channels: u16,
) {
    #[cfg(all(target_os = "windows", not(test)))]
    mmcss::boost_stream_worker();
    let mut reader = Leaper::new(reader);
    let src_rate = reader.rate as u64;
    let src_ch = reader.channels;
    let dst_ch = out_channels as usize;
    let dst_rate = out_rate as u64;
    // Two seconds absorb CPU/disk stalls; refill in short slices so the queue
    // lock is never held across a large copy.
    let limit = (out_rate as usize * 2).max(1) * dst_ch;
    let max_chunk = (out_rate as usize / 10).max(1) * dst_ch;
    // Fractions of a source frame are counted this finely, so the speed can change a little at a time.
    let one = dst_rate << 16;
    let mut generation = 0;
    let (mut tempo, turn) = {
        let q = song.queue.lock().unwrap();
        (q.tempo, q.turn)
    };
    // How long the frames that were resampled are heard, and how many went on from here.
    let mut made = 0.;
    let mut sent = 0;
    let mut phase = 0;
    // Frames of the file that are no longer in `buf`, and the jumps among what was made of them.
    let mut gone = 0;
    let mut passed: VecDeque<Ahead> = VecDeque::new();
    // Silent frames in `buf` that are not from the file, and what `made` was when it went on from here.
    let (mut silent, mut began) = (0, 0.);
    // The plan of the song, and how many of it were behind it when it went on from here.
    let (mut plan, mut behind) = (Arc::<Vec<Leap>>::default(), 0);
    let taps = output_taps(src_ch, dst_ch);
    let mut buf = Vec::new();
    let mut chunk = Vec::with_capacity(max_chunk);
    let target = (out_rate, dst_ch);
    let mut start = Start::here(src_ch, tempo, 0, turn, target, [0; 2], &song.sides);
    let mut staged = None;
    let mut phrase = None;
    let mut rebuilding = false;
    let mut stretch: Option<Stretch> = None;
    let mut spoken = Vec::new();
    // A part that is played over and over, in frames of the decoder, and what still dies away where it began again.
    let mut round: Option<(u64, u64)> = None;
    let mut joint = vec![0f32; src_ch];
    let soft = (-1. / (0.004 * src_rate.max(1) as f32)).exp();
    // Only for a song at another speed. It looks at frames on both sides, so some stay in `buf`.
    let mut between: Option<Between> = None;
    loop {
        let mut q = song.queue.lock().unwrap();
        while !q.stop && generation == q.generation && !q.retiming && (q.samples.len() >= limit || q.eof) {
            q = song.wake.wait(q).unwrap();
        }
        if q.stop {
            break;
        }
        let current = q.generation;
        let wanted = q.tempo;
        let retiming = q.retiming;
        let rebuild = q.rebuild;
        let turn = q.turn;
        let played = q.played;
        let around = q.round;
        let planned = (current != generation || q.plan.len() != plan.len()).then(|| (q.plan.clone(), q.taken));
        let space = if retiming { max_chunk } else { (limit - q.samples.len()).min(max_chunk) };
        drop(q);
        if let Some((new, taken)) = planned {
            plan = new;
            if current != generation {
                behind = taken
            }
            reader.set_plan(plan.get(behind..).unwrap_or_default())
        }
        if current != generation {
            generation = current;
            (gone, passed) = (0, VecDeque::new());
            tempo = wanted;
            sent = if rebuild.is_some() { 0 } else { played };
            made = sent as f64;
            began = made;
            stretch = (tempo.way == Way::Speech).then(|| Stretch::new(out_rate, dst_ch, tempo.speed(0)));
            between = tempo.is_record().then(|| Between::new(tempo.speed(0) * src_rate as f64 / dst_rate as f64));
            let side = if between.is_some() { SIDE } else { 0 };
            phase = side as u64 * one;
            if retiming {
                staged.get_or_insert_with(|| SampleRing::with_capacity(limit)).clear();
            }
            phrase = rebuild.map(|(_, period)| Phrase::new(out_rate, dst_ch, period));
            rebuilding = phrase.is_some();
            let place = |at: u64| around.map_or(at, |r| r.place(at));
            let from = rebuild.map_or_else(|| place(tempo.position(sent) as u64), |(leave, _)| leave);
            round = around.map(|r| (r.from * src_rate / dst_rate, r.to * src_rate / dst_rate)).filter(|(from, to)| from < to);
            joint.fill(0.);
            start = Start::new(&mut reader, from, tempo, sent, side, turn, target, &song.sides);
            // Before the first frame of the song there is silence.
            buf.clear();
            buf.resize((side - start.back) * src_ch, 0.);
            silent = (side - start.back) as u64;
        }
        // Slower speech gets longer than it was, and has to fit all the same.
        let space = if stretch.is_some() { space.min((space as f64 * tempo.speed(0) * 0.9) as usize).max(dst_ch) } else { space };
        let hungry = start.ready() * dst_ch < space;
        // Carry the last source frame and fractional phase across packet boundaries.
        // Decode and resample outside the callback's queue lock.
        let side = if between.is_some() { SIDE } else { 0 };
        if hungry && matches!(start.packet, Ok(true)) && phase / one + 1 + side as u64 >= (buf.len() / src_ch) as u64 {
            let here = buf.len();
            start.packet = reader.read(&mut buf);
            let came = ((buf.len() - here) / src_ch) as u64;
            // The part ends in here, and its first frame follows the last one.
            let ends = round.filter(|(from, to)| *to > *from && start.next < *to && start.next + came >= *to);
            if let Some((_, to)) = ends {
                buf.truncate(here + (to - start.next) as usize * src_ch)
            }
            start.next += came;
            if joint.iter().any(|x| x.abs() > 1e-5) {
                for frame in buf[here..].chunks_exact_mut(src_ch) {
                    for (x, rest) in frame.iter_mut().zip(&mut joint) {
                        *x += *rest;
                        *rest *= soft
                    }
                }
            }
            // So it does when the song is over a little before that.
            let over = matches!(start.packet, Ok(false));
            if let Some((from, _)) = ends.or(round.filter(|(_, to)| over && start.next < *to)) {
                start.packet = reader.seek(from);
                start.next = from;
                if let (Some(last), Some(first)) = (buf.len().checked_sub(src_ch).map(|n| &buf[n..]), reader.samples().get(..src_ch)) {
                    joint.iter_mut().zip(last).zip(first).for_each(|((rest, last), first)| *rest = last - first)
                }
            }
        }
        let ready = matches!(start.packet, Ok(true));
        chunk.clear();
        let frames = buf.len() / src_ch;
        // Only the bend is made here. The pitch and what is for speech take care of the pace.
        let long = if stretch.is_some() { 1. } else { 1. / tempo.pace(made as u64) };
        while hungry && chunk.len() < space {
            let i = (phase / one) as usize;
            if i >= frames || (ready && i + 1 + side >= frames) {
                break;
            }
            if let Some((_, by)) = reader.leaps.pop_front_if(|l| l.0 + silent <= gone + i as u64) {
                // What makes the song shorter after this counts its frames as they are heard.
                let at = if stretch.is_some() { began + (made - began) / tempo.speed(0) } else { made } as u64;
                passed.push_back(Ahead { at, by: by as f64 * dst_rate as f64 / src_rate as f64, counts: true })
            }
            let frac = (phase % one) as f32 / one as f32;
            let j = (i + 1).min(frames - 1);
            for tap in &taps {
                if let Some(between) = &between {
                    chunk.push(tap.sample(|sc| between.at(&buf, src_ch, sc, i, frac)));
                    continue;
                }
                let a = tap.sample(|sc| buf[i * src_ch + sc]);
                let b = tap.sample(|sc| buf[j * src_ch + sc]);
                chunk.push(a + (b - a) * frac);
            }
            phase += ((src_rate << 16) as f64 * tempo.bend(made as u64)) as u64;
            if start.lead > 0 {
                start.lead -= 1
            } else {
                made += long
            }
        }
        let past = (phase / one).min(frames as u64);
        let used = if !ready && past == frames as u64 { past } else { past.saturating_sub(side as u64) };
        phase -= used * one;
        gone += used;
        buf.drain(..used as usize * src_ch);
        let mut ended = !ready && buf.is_empty();
        if let Some(voice) = &mut start.voice {
            voice.write(&chunk, dst_ch);
            if ended {
                voice.finish()
            }
            chunk.clear();
            voice.read(&mut chunk, if start.pitch.is_some() { usize::MAX } else { space }, dst_ch);
            ended &= voice.ready() == 0
        }
        if let Some(pitch) = &mut start.pitch {
            pitch.write(&chunk, dst_ch);
            if ended {
                pitch.finish()
            }
            chunk.clear();
            pitch.read(&mut chunk, space, dst_ch);
            ended &= pitch.ready() == 0
        }
        if let Some(s) = &mut stretch {
            spoken.clear();
            s.push(&chunk, &mut spoken);
            if ended {
                s.finish(&mut spoken)
            }
            std::mem::swap(&mut chunk, &mut spoken)
        }
        sent += (chunk.len() / dst_ch) as u64;
        if rebuilding {
            if let Some(phrase) = &mut phrase {
                phrase.write(sent as usize * dst_ch - chunk.len(), &chunk);
                if sent < phrase.frames(dst_ch) && !ended {
                    continue;
                }
            }
            // The ring still plays the previous loop. Cue the unlooped lane on
            // its original clock so switching looping off is instantaneous.
            rebuilding = false;
            (made, sent) = (0., 0);
            buf.clear();
            (gone, began, phase) = (0, 0., side as u64 * one);
            start = Start::new(&mut reader, tempo.from, tempo, 0, side, turn, target, &song.sides);
            buf.resize((side - start.back) * src_ch, 0.);
            silent = (side - start.back) as u64;
            continue;
        }
        let mut q = song.queue.lock().unwrap();
        if generation == q.generation {
            if let Some(ring) = staged.as_mut().filter(|_| q.retiming) {
                // Discard the frames that elapsed while seeking. Both lanes
                // stay on the same clock, including across rapid drags.
                let skip = q.played.saturating_sub(sent - (chunk.len() / dst_ch) as u64) as usize;
                let skip = skip.min(chunk.len() / dst_ch) * dst_ch;
                ring.push(&chunk[skip..]);
                let keep = sent.saturating_sub(q.played) as usize * dst_ch;
                if ring.len() > keep {
                    let discard = ring.len() - keep;
                    ring.head = (ring.head + discard) % ring.data.len();
                    ring.len = keep;
                }
                if ring.len() >= max_chunk || ended {
                    std::mem::swap(ring, &mut q.samples);
                    if q.rebuild.take().is_some() {
                        std::mem::swap(&mut q.phrase, &mut phrase);
                    }
                    q.retiming = false;
                    q.joined = true;
                    // What was heard meanwhile may have gone another way.
                    (q.tempo, q.taken) = (tempo, behind);
                    q.ahead = std::mem::take(&mut passed);
                    q.pass_leaps()
                }
            } else {
                q.samples.push(&chunk);
                q.ahead.append(&mut passed)
            }
            if ended {
                // Stay asleep at EOF so repeat-one can seek back to the start.
                q.error = start.packet.as_ref().err().cloned();
                q.eof = true;
            }
            q.follow_pace()
        }
        drop(q);
        if !retiming {
            phrase = None;
        }
    }
    drop(reader);
    while Arc::strong_count(&song) > 1 {
        thread::sleep(Duration::from_millis(10));
    }
}

/// Errors after which the callback is never run again. The others (a short
/// underrun, an automatic reroute, no realtime priority) leave the stream alive.
fn ends_stream(kind: cpal::ErrorKind) -> bool {
    use cpal::ErrorKind::*;
    matches!(
        kind,
        DeviceNotAvailable | StreamInvalidated | HostUnavailable
    )
}

fn on_stream_error(lost: &Arc<AtomicBool>) -> impl FnMut(cpal::Error) + Send + 'static {
    let lost = lost.clone();
    move |err| {
        eprintln!("audio stream error: {err}");
        if ends_stream(err.kind()) {
            lost.store(true, Ordering::Relaxed);
        }
    }
}

/// Whether this is a test, or the lab on made-up data. Neither may be heard, or disturb what is playing.
#[cfg(any(test, feature = "lab"))]
pub(crate) fn silent() -> bool {
    cfg!(test) || std::env::var_os("RUSTIFY_FIXTURE").is_some()
}

/// Something that can take the sound.
pub(crate) enum Output {
    /// The name of a device that is made up, and whether it was chosen or is the one of the system.
    #[cfg(any(test, feature = "lab"))]
    Silent(String, bool),
    Away,
    #[cfg(target_os = "linux")]
    Server(pulseaudio::Client, Option<String>),
    #[cfg(windows)]
    Alone(Arc<exclusive::Hub>),
    Device(cpal::Device, cpal::StreamConfig),
}

/// Keeps an output playing until it is dropped.
enum Stream {
    #[cfg(any(test, feature = "lab"))]
    Silent { _stream: Arc<()>, on: String, chosen: bool },
    Away { _stream: Arc<()> },
    #[cfg(target_os = "linux")]
    Server(pulse::Stream),
    #[cfg(windows)]
    Alone(exclusive::Stream),
    Device {
        stream: cpal::Stream,
        _device: cpal::Device,
    },
}

// Only a sound server resamples for us and wants to know what plays.
#[cfg_attr(not(target_os = "linux"), allow(unused_variables))]
impl Output {
    /// The output for music of `rate`, and whether it is ours alone where that was asked for. If it cannot be, it is
    /// shared with other programs like any other.
    fn find(id: Option<&str>, rate: u32) -> Result<(Self, Option<Exclusive>), String> {
        if away::is_away(id) {
            #[cfg(windows)]
            exclusive::let_go();
            return Ok((Self::Away, None));
        }
        let (alone, id) = exclusive::split(id);
        #[cfg(any(test, feature = "lab"))]
        if silent() {
            let state = match id {
                Some("Speakers") => Exclusive::Refused(exclusive::Refusal::InUse),
                _ => Exclusive::Held { rate: rate.max(44_100), bits: 24, volume: 1. },
            };
            return Ok((Self::share(id)?, alone.then_some(state)));
        }
        #[cfg(windows)]
        if alone {
            match exclusive::hold(id, rate, || wasapi::start(id, rate)) {
                Ok(hub) => {
                    let state = hub.state();
                    return Ok((Self::Alone(hub), Some(state)));
                }
                Err(no) => return Ok((Self::share(id)?, Some(Exclusive::Refused(no)))),
            }
        }
        #[cfg(windows)]
        exclusive::let_go();
        Ok((Self::share(id)?, None))
    }

    pub(crate) fn share(id: Option<&str>) -> Result<Self, String> {
        #[cfg(any(test, feature = "lab"))]
        if silent() {
            let all = crate::outputs::pretend::all();
            let chosen = all.iter().find(|name| id == Some(name.as_str()));
            let on = chosen.or(all.first()).ok_or("audio output device unavailable")?;
            return Ok(Self::Silent(on.clone(), chosen.is_some()));
        }
        #[cfg(target_os = "linux")]
        if id.is_none_or(|id| id.starts_with(pulse::SCHEME)) {
            if let Some(server) = pulse::connect() {
                let sink = id.and_then(|id| id.strip_prefix(pulse::SCHEME));
                return Ok(Self::Server(server, sink.map(str::to_owned)));
            }
        }
        let host = cpal::default_host();
        // A chosen device that is unplugged must not leave the player silent.
        let device = id
            .and_then(|raw| raw.parse().ok())
            .and_then(|id| host.device_by_id(&id))
            .or_else(|| host.default_output_device())
            .ok_or("audio output device unavailable")?;
        let mut config = device
            .default_output_config()
            .map_err(|e| format!("default output config: {e}"))?
            .config();
        #[cfg(target_os = "windows")]
        {
            // Shared-mode WASAPI otherwise queues only one device period (~10 ms). Extra
            // slack keeps late callbacks from reaching the speakers while the PC is busy.
            config.buffer_size = cpal::BufferSize::Fixed(((config.sample_rate as u64 * 80 / 1000) as u32).max(1));
        }
        Ok(Self::Device(device, config))
    }

    /// The device behind it, where the system tells.
    pub(crate) fn sink(&self) -> Option<Sink> {
        match self {
            #[cfg(any(test, feature = "lab"))]
            Self::Silent(name, _) => Some(Sink { id: name.clone(), name: name.clone() }),
            Self::Away => None,
            #[cfg(target_os = "linux")]
            Self::Server(server, sink) => pulse::sink(server, sink.as_deref()),
            #[cfg(windows)]
            Self::Alone(hub) => Self::share(hub.id.as_deref()).ok()?.sink(),
            Self::Device(device, _) => Sink::of(device),
        }
    }

    /// Sample rate and channels to play music of `rate` in.
    fn format(&self, rate: u32) -> (u32, u16) {
        match self {
            #[cfg(any(test, feature = "lab"))]
            Self::Silent(..) => (rate.max(44_100), 2),
            Self::Away => (rate.max(44_100), 2),
            // The equalizer is made for 44.1 kHz and more.
            #[cfg(target_os = "linux")]
            Self::Server(..) => (rate.max(44_100), pulse::CHANNELS),
            #[cfg(windows)]
            Self::Alone(hub) => (hub.format.rate, hub.format.channels),
            Self::Device(_, config) => (config.sample_rate, config.channels),
        }
    }

    /// `fill` writes what comes next, and tells whether there is anything to hear.
    fn play(
        self,
        rate: u32,
        title: &str,
        lost: Arc<AtomicBool>,
        #[allow(unused_mut)]
        mut fill: impl FnMut(&mut [f32], Option<Duration>) -> bool + Send + 'static,
    ) -> Result<Stream, String> {
        match self {
            #[cfg(any(test, feature = "lab"))]
            Self::Silent(on, chosen) => {
                let stream = Arc::new(());
                let playing = Arc::downgrade(&stream);
                #[cfg(test)]
                let title = title.to_owned();
                thread::spawn(move || {
                    let mut buffer = vec![0.; rate as usize / 100 * 2];
                    let mut next = Instant::now();
                    while playing.strong_count() > 0 {
                        fill(&mut buffer, None);
                        #[cfg(test)]
                        clicks::TAPES.lock().unwrap().entry(title.clone()).or_default().extend(&buffer);
                        // Like a sound card it never makes up for lost time, which no decoder could follow.
                        next = (next + Duration::from_millis(10)).max(Instant::now());
                        thread::sleep(next.saturating_duration_since(Instant::now()));
                    }
                });
                Ok(Stream::Silent { _stream: stream, on, chosen })
            }
            Self::Away => {
                let stream = Arc::new(());
                let playing = Arc::downgrade(&stream);
                thread::spawn(move || {
                    let mut buffer = vec![0.; rate as usize / 100 * 2];
                    let mut next = Instant::now();
                    while playing.strong_count() > 0 {
                        for _ in 0..away::CLOCK.turns() {
                            fill(&mut buffer, None);
                        }
                        // After the computer slept, there is nothing to make up for: the speaker tells how far it is.
                        next = (next + away::TURN).max(Instant::now());
                        thread::sleep(next.saturating_duration_since(Instant::now()).max(Duration::from_millis(1)));
                    }
                });
                Ok(Stream::Away { _stream: stream })
            }
            #[cfg(target_os = "linux")]
            Self::Server(server, sink) => {
                // It asks for as much as is missing from its buffer.
                let fill = move |output: &mut [f32]| {
                    let asked = Duration::from_secs_f64((output.len() / pulse::CHANNELS as usize) as f64 / rate.max(1) as f64);
                    fill(output, Some(pulse::BUFFER.saturating_sub(asked)));
                };
                pulse::play(&server, sink.as_deref(), rate, title, fill).map(Stream::Server)
            }
            #[cfg(windows)]
            Self::Alone(hub) => hub.play(Box::new(fill), lost).map(Stream::Alone),
            Self::Device(device, config) => {
                let fill = Arc::new(Mutex::new(fill));
                let build = |config: cpal::StreamConfig| {
                    let fill = fill.clone();
                    #[cfg(target_os = "windows")]
                    let mut boost = mmcss::Boost::new();
                    device.build_output_stream(
                        config,
                        move |output: &mut [f32], info: &cpal::OutputCallbackInfo| {
                            #[cfg(target_os = "windows")]
                            boost.ensure();
                            if let Ok(mut fill) = fill.lock() {
                                let time = info.timestamp();
                                fill(output, Some(time.playback.duration_since(time.callback)));
                            } else {
                                output.fill(0.);
                            }
                        },
                        on_stream_error(&lost),
                        None,
                    )
                };
                let stream = match build(config) {
                    Ok(stream) => stream,
                    Err(first) => {
                        if config.buffer_size != cpal::BufferSize::Default {
                            let retry = cpal::StreamConfig {
                                buffer_size: cpal::BufferSize::Default,
                                ..config
                            };
                            build(retry).map_err(|e| format!("build output stream: {first}; retry: {e}"))?
                        } else {
                            return Err(format!("build output stream: {first}"));
                        }
                    }
                };
                stream.play().map_err(|e| format!("play stream: {e}"))?;
                Ok(Stream::Device {
                    stream,
                    _device: device,
                })
            }
        }
    }
}

/// ALSA lists a device once for every way to open it, a dozen times in all. `sysdefault` takes any
/// format and shares the device with other apps. What it leaves out, like HDMI, has `plughw`,
/// which at least takes any format.
#[cfg(target_os = "linux")]
fn one_way_each(list: Vec<(String, String)>) -> Vec<(String, String)> {
    let shared = |id: &str| id.starts_with("alsa:sysdefault:CARD=");
    // Some systems list cards by name and by number. By number is what cpal adds to all of them.
    let direct = |id: &str| {
        id.strip_prefix("alsa:plughw:CARD=")
            .is_some_and(|card| card.starts_with(|c: char| c.is_ascii_digit()))
    };
    let names: HashSet<_> = list
        .iter()
        .filter(|(id, _)| shared(id))
        .map(|(_, name)| name.clone())
        .collect();
    list.into_iter()
        .filter(|(id, name)| shared(id) || direct(id) && !names.contains(name))
        .collect()
}

impl Player {
    /// Stable host ID and user-facing name of each local audio output.
    pub fn outputs() -> Vec<(String, String)> {
        #[cfg(any(test, feature = "lab"))]
        if silent() {
            return crate::outputs::pretend::all().into_iter().map(|name| (name.clone(), name)).collect();
        }
        #[cfg(target_os = "linux")]
        if let Some(server) = pulse::connect() {
            return pulse::outputs(&server);
        }
        let host = cpal::default_host();
        let Ok(devices) = host.output_devices() else {
            return Vec::new();
        };
        let list = devices
            .filter_map(|d| {
                Some((
                    d.id().ok()?.to_string(),
                    d.description().ok()?.name().to_owned(),
                ))
            })
            .collect();
        #[cfg(target_os = "linux")]
        let list = one_way_each(list);
        list
    }

    pub fn play(samples: &[f32], sample_rate: u32, channels: u16) -> Result<Self, String> {
        Self::play_on(samples, sample_rate, channels, None)
    }

    pub fn play_on(
        samples: &[f32],
        sample_rate: u32,
        channels: u16,
        id: Option<&str>,
    ) -> Result<Self, String> {
        Self::play_with_eq(
            samples,
            sample_rate,
            channels,
            id,
            Arc::new(EqShared::new()),
        )
    }

    pub fn play_with_eq(
        samples: &[f32],
        sample_rate: u32,
        channels: u16,
        id: Option<&str>,
        eq: Arc<EqShared>,
    ) -> Result<Self, String> {
        Self::play_owned(
            samples.to_vec(),
            sample_rate,
            channels,
            id,
            eq,
            1.,
            "Rustify",
        )
    }

    /// `title` is what mixers call the stream.
    pub fn play_owned(
        source: Vec<f32>,
        sample_rate: u32,
        channels: u16,
        id: Option<&str>,
        eq: Arc<EqShared>,
        initial_volume: f32,
        title: &str,
    ) -> Result<Self, String> {
        let src_channels = channels.max(1) as usize;
        let src_rate = sample_rate.max(1);
        let (output, exclusive) = Output::find(id, src_rate)?;
        let sink = output.sink();
        let (out_rate, out_channels) = output.format(src_rate);
        let src_frames = (source.len() / src_channels) as u64;
        let lost = Arc::new(AtomicBool::new(false));
        let total_out_frames = src_frames as u64 * out_rate as u64 / src_rate as u64;
        let ratio = src_rate as f64 / out_rate as f64;
        let position = Arc::new(AtomicU64::new(0));
        let playing = Arc::new(AtomicBool::new(true));
        let finished = Arc::new(AtomicBool::new(false));
        let volume = Arc::new(AtomicU32::new(amplitude(initial_volume).to_bits()));
        let gain = Arc::new(AtomicU32::new(0.0f32.to_bits()));
        let heard = Arc::new(Mutex::new(Heard::default()));
        let pos = position.clone();
        let ears = heard.clone();
        let plying = playing.clone();
        let fin = finished.clone();
        let vol = volume.clone();
        let gain_state = gain.clone();
        let eq_rt = eq.clone();
        let fade_step = 1.0 / (FADE_SECS * out_rate.max(1) as f32).max(1.0);
        let mut fx = EqRuntime::new(eq_rt, out_rate as f32, out_channels as usize);
        let mut level = amplitude(initial_volume);
        let mut splice = Splice::new(out_channels as usize, out_rate);
        let taps = output_taps(src_channels, out_channels as usize);
        let mut next = 0;
        let stream = output.play(out_rate, title, lost.clone(), move |output: &mut [f32], delay| {
            let now = Instant::now();
            fx.begin_buffer_at(now, delay);
            let frames = output.len() / out_channels as usize;
            let out_ch = out_channels as usize;
            let playing_now = plying.load(Ordering::Relaxed);
            let mut fade = f32::from_bits(gain_state.load(Ordering::Relaxed));
            let volume = f32::from_bits(vol.load(Ordering::Relaxed));
            if !playing_now && fade <= 0.0001 {
                gain_state.store(0f32.to_bits(), Ordering::Relaxed);
                level = volume;
                splice.silence(output);
                return false;
            }
            let target = if playing_now { 1.0 } else { 0.0 };
            let mut frame = pos.load(Ordering::Relaxed);
            if frame != next {
                splice.cut();
                fade = 0.;
            }
            let mut played = frames;
            for i in 0..frames {
                if fade < target {
                    fade = (fade + fade_step).min(target);
                } else if fade > target {
                    fade = (fade - fade_step).max(target);
                }
                if frame >= total_out_frames {
                    fin.store(true, Ordering::Relaxed);
                }
                if frame >= total_out_frames || !playing_now && fade <= 0.0001 {
                    played = i;
                    break;
                }
                let src_pos = frame as f64 * ratio;
                let i0 = src_pos.floor() as u64;
                let frac = (src_pos - i0 as f64) as f32;
                let i1 = (i0 + 1).min(src_frames.saturating_sub(1));
                let base0 = i0 as usize * src_channels;
                let base1 = i1 as usize * src_channels;
                level += (volume - level).clamp(-fade_step, fade_step);
                for (c, tap) in taps.iter().enumerate() {
                    let s0 = tap.sample(|sc| *source.get(base0 + sc).unwrap_or(&0.0));
                    let s1 = tap.sample(|sc| *source.get(base1 + sc).unwrap_or(&s0));
                    output[i * out_ch + c] = s0 + (s1 - s0) * frac;
                }
                let out = &mut output[i * out_ch..(i + 1) * out_ch];
                fx.frame(out, level * fade);
                splice.frame(out);
                frame += 1;
            }
            if played < frames {
                splice.cut();
                splice.silence(&mut output[played * out_ch..]);
            }
            next = frame;
            pos.store(frame, Ordering::Relaxed);
            if let Some(mut heard) = ears.try_lock().ok().filter(|_| played > 0) {
                heard.took(frame, played, now, delay, out_rate)
            }
            gain_state.store(fade.to_bits(), Ordering::Relaxed);
            true
        })?;
        Ok(Self {
            inner: PlayerInner::Full(FullInner {
                stream,
                out_rate,
                src_frames,
                src_rate,
                position,
                heard,
                playing,
                finished,
                volume,
                gain,
                eq,
            }),
            lost,
            let_go: Default::default(),
            sink,
            exclusive,
        })
    }

    /// Decode and resample on a worker, buffering at most 500 ms of output.
    pub fn play_stream(data: Arc<Vec<u8>>, duration_ms: u64) -> Result<Self, String> {
        Self::play_stream_on(data, duration_ms, None)
    }

    pub fn play_stream_on(
        data: Arc<Vec<u8>>,
        duration_ms: u64,
        id: Option<&str>,
    ) -> Result<Self, String> {
        Self::play_stream_with_eq(data, duration_ms, id, Arc::new(EqShared::new()))
    }

    pub fn play_stream_with_eq(
        data: Arc<Vec<u8>>,
        duration_ms: u64,
        id: Option<&str>,
        eq: Arc<EqShared>,
    ) -> Result<Self, String> {
        Self::play_decoder(
            StreamDecoder::audio(data)?,
            duration_ms,
            id,
            eq,
            1.,
            "Rustify",
        )
    }

    /// `title` is what mixers call the stream.
    pub fn play_decoder(
        reader: StreamDecoder,
        duration_ms: u64,
        id: Option<&str>,
        eq: Arc<EqShared>,
        initial_volume: f32,
        title: &str,
    ) -> Result<Self, String> {
        Self::open_decoder(reader, duration_ms, id, eq, initial_volume, title, true)
    }

    /// Cue the outgoing track without leaking its first frames before the preview seek.
    pub fn cue_decoder(
        reader: StreamDecoder,
        duration_ms: u64,
        id: Option<&str>,
        eq: Arc<EqShared>,
        initial_volume: f32,
    ) -> Result<Self, String> {
        Self::open_decoder(reader, duration_ms, id, eq, initial_volume, "Rustify Mix", false)
    }

    fn open_decoder(
        reader: StreamDecoder,
        duration_ms: u64,
        id: Option<&str>,
        eq: Arc<EqShared>,
        initial_volume: f32,
        title: &str,
        playing: bool,
    ) -> Result<Self, String> {
        let duration_ms = if duration_ms == 0 {
            reader.duration_ms
        } else {
            duration_ms
        };
        let (output, exclusive) = Output::find(id, reader.rate)?;
        let sink = output.sink();
        let (out_rate, out_channels) = output.format(reader.rate);
        let out_ch = out_channels.max(1) as usize;
        let song = Arc::new(Song::of(&reader, out_rate, out_ch, duration_ms));
        let shared = Arc::new(StreamShared {
            mix: Mutex::new(Mix::new(song.clone(), out_ch)),
            heard: Mutex::new(Heard::default()),
            handovers: AtomicU64::new(0),
            mixing: AtomicBool::new(false),
            playing: AtomicBool::new(playing),
            finished: AtomicBool::new(false),
            volume: AtomicU32::new(amplitude(initial_volume).to_bits()),
            gain: AtomicU32::new(0.0f32.to_bits()),
            rise: AtomicU32::new(0),
            eq,
        });
        let sh = shared.clone();
        let fade_step = 1.0 / (FADE_SECS * out_rate.max(1) as f32).max(1.0);
        let eq_rt = shared.eq.clone();
        let mut fx = EqRuntime::new(eq_rt, out_rate as f32, out_ch);
        let mut level = amplitude(initial_volume);
        let mut splice = Splice::new(out_ch, out_rate);
        let mut blender = Blender::new(out_rate, out_ch);
        let mut cuts = 0;
        let mut edits = 0;
        let mut handovers = 0;
        let lost = Arc::new(AtomicBool::new(false));
        #[cfg(test)]
        let name = title.to_owned();
        let stream = output.play(out_rate, title, lost.clone(), move |output: &mut [f32], delay| {
            let now = Instant::now();
            #[cfg(test)]
            clicks::wait_for_decoder(&name, &sh, output.len());
            fx.begin_buffer_at(now, delay);
            let frames = output.len() / out_ch;
            let playing_now = sh.playing.load(Ordering::Relaxed);
            let mut fade = f32::from_bits(sh.gain.load(Ordering::Relaxed));
            let volume = f32::from_bits(sh.volume.load(Ordering::Relaxed));
            if !playing_now && fade <= 0.0001 {
                sh.gain.store(0f32.to_bits(), Ordering::Relaxed);
                level = volume;
                splice.silence(output);
                return false;
            }
            let target = if playing_now { 1.0 } else { 0.0 };
            let wanted = if playing_now {
                frames
            } else {
                frames.min((fade / fade_step).ceil() as usize)
            };
            let Ok(mut mix) = sh.mix.lock() else {
                output.fill(0.);
                return false;
            };
            if std::mem::replace(&mut cuts, mix.cuts) != mix.cuts {
                splice.cut();
                fade = 0.;
            }
            let count = mix.fill(&mut output[..wanted * out_ch], &mut blender);
            let mut join = std::mem::replace(&mut edits, mix.edits) != mix.edits;
            // A handover publishes the incoming position and overlap together.
            if let Ok(mut heard) = sh.heard.try_lock() {
                let end = mix.position();
                if count > 0 || end != heard.end {
                    heard.took(end, count / out_ch, now, delay, out_rate);
                    heard.faster = mix.speed() - 1.;
                    heard.round = mix.round();
                    if let Some((since, by)) = mix.leapt((count / out_ch) as u64) {
                        heard.leapt(since, by, out_rate)
                    }
                }
                if std::mem::replace(&mut handovers, mix.handovers) != mix.handovers {
                    heard.from = end
                }
            }
            sh.mixing.store(mix.is_mixing(), Ordering::Release);
            sh.handovers.store(mix.handovers, Ordering::Release);
            if playing_now && mix.is_over() {
                sh.finished.store(true, Ordering::Relaxed);
            }
            fx.comes_with(mix.treated(), volume);
            drop(mix);
            let rise = f32::from_bits(sh.rise.load(Ordering::Relaxed));
            let up = if rise > 0. { rise.min(fade_step) } else { fade_step };
            for frame in output[..count].chunks_exact_mut(out_ch) {
                fade = if playing_now {
                    (fade + up).min(target)
                } else {
                    (fade - fade_step).max(target)
                };
                level += (volume - level).clamp(-fade_step, fade_step);
                fx.frame(frame, level * fade);
                if std::mem::take(&mut join) {
                    splice.join(frame);
                }
                splice.frame(frame);
            }
            if count < output.len() {
                splice.cut();
                fade = 0.;
                splice.silence(&mut output[count..]);
            }
            if fade >= 1. {
                sh.rise.store(0, Ordering::Relaxed)
            }
            sh.gain.store(fade.to_bits(), Ordering::Relaxed);
            true
        })?;
        thread::spawn(move || run_stream_producer(reader, song, out_rate, out_channels));
        Ok(Self {
            inner: PlayerInner::Stream(StreamInner {
                stream,
                shared,
                out_rate,
                seen_handovers: AtomicU64::new(0),
            }),
            lost,
            let_go: Default::default(),
            sink,
            exclusive,
        })
    }

    /// Mixes the start of another song into the end of this one, in the same stream. Replaces a
    /// blend that has not begun. `false` when there is nothing to blend.
    pub fn blend_into(&self, reader: StreamDecoder, duration_ms: u64, blend: Blend) -> bool {
        let PlayerInner::Stream(s) = &self.inner else { return false };
        // The stream keeps the rate it was opened with, and going far below that of a song without a
        // filter is heard.
        if reader.rate > s.out_rate * 5 / 4 {
            return false;
        }
        let duration_ms = if duration_ms == 0 { reader.duration_ms } else { duration_ms };
        let Ok(mix) = s.shared.mix.lock() else { return false };
        let (song_ms, channels) = (mix.song.duration_ms, mix.channels);
        let pace = mix.song.queue.lock().map_or(1., |q| q.pace);
        drop(mix);
        let Some(planned) = blend.fit(song_ms, duration_ms) else { return false };
        let paces = [pace, reader.pace];
        let blend = planned.paced(pace);
        let frames = |ms: u64| ms * s.out_rate as u64 / 1000;
        let length = frames(blend.length_ms);
        let song = Arc::new(Song::of(&reader, s.out_rate, channels, duration_ms));
        if let Ok(mut q) = song.queue.lock() {
            q.tempo = Tempo::entering(frames(blend.enter_ms), &blend, paces, reader.way, length, s.out_rate);
            q.generation = 1;
        }
        // The longest menu choice is sixteen beats. Longer phrases at very
        // slow tempos can be requested later without reserving 35s for every pair.
        let reserve = (u64::from(s.out_rate) * 16).max(frames(u64::from(blend.loop_ms)) + 1);
        let phrase = Phrase::new(s.out_rate, channels, length.min(reserve));
        let next = Next { song: song.clone(), planned, blend, paces, leave: frames(blend.leave_ms), length, at: 0, wait_for_input: false, bypassed: false, heard: false };
        let Ok(mut mix) = s.shared.mix.lock() else { return false };
        if mix.is_mixing() {
            return false;
        }
        let Ok(mut q) = mix.song.queue.lock() else { return false };
        let old_phrase = q.phrase.replace(phrase);
        drop(q);
        let old = mix.next.replace(next);
        drop(mix);
        drop(old_phrase);
        if let Some(old) = old {
            old.song.stop();
        }
        let out_rate = s.out_rate;
        thread::spawn(move || run_stream_producer(reader, song, out_rate, channels as u16));
        true
    }

    /// How fast speech goes on. `false` where that cannot be changed now, as while two songs sound.
    pub fn set_pace(&self, pace: f32) -> bool {
        let PlayerInner::Stream(s) = &self.inner else { return false };
        s.shared.mix.lock().is_ok_and(|mut mix| mix.set_pace(pace.clamp(0.5, 3.)))
    }

    /// Plays from `part.0` to `part.1` over and over, in ms, without a gap between the end and the beginning.
    /// `false` where that is not possible now, as while two songs sound.
    pub fn go_around(&self, part: Option<(u64, u64)>) -> bool {
        let PlayerInner::Stream(s) = &self.inner else { return false };
        let frames = |ms: u64| (ms * s.out_rate as u64).div_ceil(1000);
        // Less than this is a tone, and the decoder could not keep up.
        let round = part.map(|(from, to)| Round { from: frames(from), to: frames(to) }).filter(|r| r.to >= r.from + s.out_rate as u64 / 5);
        s.shared.mix.lock().is_ok_and(|mut mix| mix.go_around(round)) && round.is_some() == part.is_some()
    }

    /// Whether a cued blend can start even when it has no lead-in.
    pub fn blend_ready(&self) -> bool {
        let PlayerInner::Stream(s) = &self.inner else { return false };
        let Ok(mix) = s.shared.mix.lock() else { return false };
        mix.song.queue.lock().is_ok_and(|q| q.is_ready())
            && mix.next.as_ref().is_some_and(|next| next.song.queue.lock().is_ok_and(|q| q.is_ready()))
    }

    /// Change a cued or already audible transition without replacing the stream.
    /// An editor audition skips any remaining lead-in on its first edit; ordinary
    /// playback keeps the outgoing song's clock until the scheduled handover.
    pub fn update_blend(&self, blend: Blend, audition: bool) -> bool {
        let PlayerInner::Stream(s) = &self.inner else { return false };
        s.shared.mix.lock().is_ok_and(|mut mix| s.plan_blend(&mut mix, blend, audition))
    }

    /// Plays the song that is heard at another tempo, and the one that comes after it. `way` tells what
    /// becomes of the key, and the sound goes on where it is.
    pub fn set_tempo(&self, now: f32, next: f32, way: Way) {
        let PlayerInner::Stream(s) = &self.inner else { return };
        let Ok(mut mix) = s.shared.mix.lock() else { return };
        let paces = [now, next].map(crate::local::song_pace);
        mix.shown().set_tempo(paces[0], way);
        let Some(coming) = mix.next.as_ref().filter(|n| n.at == 0) else { return };
        if let Ok(mut q) = coming.song.queue.lock() {
            if coming.paces == paces && q.way == way {
                return;
            }
            (q.pace, q.way) = (paces[1], way)
        }
        let planned = coming.planned;
        s.plan_blend(&mut mix, planned, false);
    }

    /// Hear just B, retaining the outgoing lane until Undo or the end of the overlap.
    pub fn bypass_blend(&self) -> bool {
        let PlayerInner::Stream(s) = &self.inner else { return false };
        let Ok(mut mix) = s.shared.mix.lock() else { return false };
        let Some(next) = mix.next.as_mut().filter(|n| n.at > 0) else { return false };
        if !next.bypassed {
            let Ok(mut q) = next.song.queue.lock() else { return false };
            if q.tempo.speed(q.played) != q.pace as f64 {
                let tempo = q.tempo_at(q.tempo.position(q.played) as u64);
                q.cue(tempo, true);
                next.song.wake.notify_one();
            }
        }
        next.bypassed = true;
        mix.edits += 1;
        true
    }

    /// Drop the outgoing tail after handover. The queue is already on song B.
    pub fn finish_blend(&self) {
        let PlayerInner::Stream(s) = &self.inner else { return };
        let Ok(mut mix) = s.shared.mix.lock() else { return };
        if let Some(next) = mix.next.take_if(|next| next.at > 0) {
            std::mem::replace(&mut mix.song, next.song).stop();
            mix.edits += 1;
            s.shared.mixing.store(false, Ordering::Release);
        }
    }

    /// Goes on with these jumps inside the song that is heard, in their order. A seek forgets them. `false` while
    /// two songs sound together, which keep each other's time.
    pub fn set_leaps(&self, leaps: &[Leap]) -> bool {
        self.leaps(leaps, false)
    }
    pub fn add_leaps(&self, leaps: &[Leap]) -> bool {
        self.leaps(leaps, true)
    }
    fn leaps(&self, leaps: &[Leap], more: bool) -> bool {
        let PlayerInner::Stream(s) = &self.inner else { return true };
        let Ok(mix) = s.shared.mix.lock() else { return true };
        if mix.is_mixing() {
            return false;
        }
        if let Ok(mut q) = mix.song.queue.lock() {
            q.set_leaps(leaps, more);
            mix.song.wake.notify_one()
        }
        true
    }
    /// How many of them were played.
    pub fn leaps_taken(&self) -> usize {
        let PlayerInner::Stream(s) = &self.inner else { return 0 };
        s.shared.mix.lock().map_or(0, |mix| mix.shown().queue.lock().map_or(0, |q| q.taken))
    }
    /// Moves the song that is heard into another key, and the one that comes after it. The sound
    /// goes on where it is.
    pub fn transpose(&self, now: f32, next: f32) {
        self.turn(now, next, |turn, shift| turn.shift = shift.clamp(-crate::MAX_SHIFT, crate::MAX_SHIFT))
    }
    /// Takes so much of the voice away, from 0 to 1. The sound goes on where it is.
    pub fn quiet_voice(&self, now: f32, next: f32) {
        self.turn(now, next, |turn, amount| turn.voice = amount.clamp(0., 1.))
    }
    /// The song that is heard is the same on both sides, so its voice cannot be told from the rest.
    pub fn is_one_sided(&self) -> bool {
        let PlayerInner::Stream(s) = &self.inner else { return false };
        s.shared.mix.lock().is_ok_and(|mix| mix.shown().sides.are_one())
    }
    fn turn(&self, now: f32, next: f32, change: impl Fn(&mut Turn, f32)) {
        let PlayerInner::Stream(s) = &self.inner else { return };
        let Ok(mix) = s.shared.mix.lock() else { return };
        let coming = mix.next.as_ref().filter(|n| n.at == 0).map(|n| (&n.song, next));
        for (song, value) in std::iter::once((mix.shown(), now)).chain(coming) {
            if let Ok(mut q) = song.queue.lock() {
                let mut turn = q.turn;
                change(&mut turn, value);
                q.retune(turn);
                song.wake.notify_one()
            }
        }
    }

    /// Changes what the song that is heard is multiplied by, and the one that comes after it.
    pub fn set_gain(&self, now: f32, next: f32) {
        let PlayerInner::Stream(s) = &self.inner else { return };
        let [now, next] = [now, next].map(|gain| if gain.is_finite() { gain.clamp(0., 8.) } else { 1. });
        let Ok(mix) = s.shared.mix.lock() else { return };
        if let Ok(mut q) = mix.shown().queue.lock() {
            q.gain = now
        }
        if let Some(next_song) = mix.next.as_ref().filter(|n| n.at == 0) {
            if let Ok(mut q) = next_song.song.queue.lock() {
                (q.gain, q.level) = (next, next)
            }
        }
    }

    /// Forgets the song that was to be mixed in. `false` when it already sounds.
    pub fn drop_next(&self) -> bool {
        let PlayerInner::Stream(s) = &self.inner else { return true };
        let Ok(mut mix) = s.shared.mix.lock() else { return true };
        if let Some(next) = mix.next.take_if(|next| next.at == 0) {
            next.song.stop();
            if let Ok(mut q) = mix.song.queue.lock() {
                q.phrase = None;
            }
        }
        mix.next.is_none()
    }

    /// The output is within the overlap, including a temporarily bypassed one.
    pub fn is_mixing(&self) -> bool {
        matches!(&self.inner, PlayerInner::Stream(s) if s.shared.mixing.load(Ordering::Acquire))
    }

    /// Whether the incoming song took over since the last call. From then on everything here is
    /// about that song.
    pub fn take_handover(&self) -> bool {
        let PlayerInner::Stream(s) = &self.inner else { return false };
        let now = s.shared.handovers.load(Ordering::Acquire);
        s.seen_handovers.swap(now, Ordering::Relaxed) != now
    }

    fn stream(&self) -> &Stream {
        let (PlayerInner::Full(FullInner { stream, .. }) | PlayerInner::Stream(StreamInner { stream, .. })) = &self.inner;
        stream
    }

    /// What takes the sound, for bug reports.
    pub fn backend(&self) -> &'static str {
        match self.stream() {
            #[cfg(any(test, feature = "lab"))]
            Stream::Silent { .. } => "silent lab output",
            Stream::Away { .. } => "a speaker in the network",
            #[cfg(target_os = "linux")]
            Stream::Server(_) => "PulseAudio protocol",
            #[cfg(windows)]
            Stream::Alone(_) => "WASAPI exclusive",
            Stream::Device { .. } => cpal::default_host().id().name(),
        }
    }

    /// What became of the wish to have the output alone. `None` if there was none.
    pub fn exclusive(&self) -> Option<Exclusive> {
        #[cfg(windows)]
        if let PlayerInner::Full(FullInner { stream: Stream::Alone(stream), .. }) | PlayerInner::Stream(StreamInner { stream: Stream::Alone(stream), .. }) = &self.inner {
            return Some(stream.state());
        }
        self.exclusive
    }

    /// `slider` goes from 0 to 1.
    pub fn set_volume(&self, slider: f32) {
        let bits = amplitude(slider).to_bits();
        match &self.inner {
            PlayerInner::Full(f) => f.volume.store(bits, Ordering::Relaxed),
            PlayerInner::Stream(s) => s.shared.volume.store(bits, Ordering::Relaxed),
        }
    }

    pub fn volume(&self) -> f32 {
        let bits = match &self.inner {
            PlayerInner::Full(f) => f.volume.load(Ordering::Relaxed),
            PlayerInner::Stream(s) => s.shared.volume.load(Ordering::Relaxed),
        };
        f32::from_bits(bits)
    }

    /// Updates the six-band equalizer; changes are picked up smoothly by the
    /// realtime callback without restarting playback.
    pub fn set_equalizer(&self, enabled: bool, gains: &[f32; EQ_BANDS]) {
        match &self.inner {
            PlayerInner::Full(f) => f.eq.set(enabled, gains),
            PlayerInner::Stream(s) => s.shared.eq.set(enabled, gains),
        }
    }

    pub fn position_ms(&self) -> u64 {
        let (heard, rate) = match &self.inner {
            PlayerInner::Full(f) => (&*f.heard, f.out_rate),
            PlayerInner::Stream(s) => (&s.shared.heard, s.out_rate),
        };
        let heard = heard.lock().map_or_else(|e| **e.get_ref(), |h| *h);
        let at = heard.frame(Instant::now(), rate);
        heard.round.map_or(at, |r| r.place(at)) * 1000 / rate.max(1) as u64
    }

    pub fn total_ms(&self) -> u64 {
        match &self.inner {
            PlayerInner::Full(f) => f.src_frames * 1000 / f.src_rate.max(1) as u64,
            PlayerInner::Stream(s) => s.shared.mix.lock().map_or(0, |mix| mix.shown().duration_ms),
        }
    }

    pub fn is_finished(&self) -> bool {
        match &self.inner {
            PlayerInner::Full(f) => f.finished.load(Ordering::Relaxed),
            PlayerInner::Stream(s) => s.shared.finished.load(Ordering::Relaxed),
        }
    }

    /// The sound server went away, as when PipeWire restarts. Only a new player will be heard.
    pub fn is_lost(&self) -> bool {
        match self.stream() {
            #[cfg(any(test, feature = "lab"))]
            Stream::Silent { on, chosen, .. } => {
                let all = crate::outputs::pretend::all();
                !all.contains(on) || !chosen && all.first() != Some(on)
            }
            Stream::Away { .. } => false,
            #[cfg(target_os = "linux")]
            Stream::Server(stream) => stream.is_lost(),
            #[cfg(windows)]
            Stream::Alone(stream) => self.lost.load(Ordering::Relaxed) || stream.moved(wasapi::usual),
            Stream::Device { .. } => self.lost.load(Ordering::Relaxed),
        }
    }

    /// The sound server behind it, unless the sound goes to a device without one.
    #[cfg(target_os = "linux")]
    pub(crate) fn server(&self) -> Option<&pulseaudio::Client> {
        let (PlayerInner::Full(FullInner { stream, .. }) | PlayerInner::Stream(StreamInner { stream, .. })) = &self.inner;
        match stream {
            Stream::Server(stream) => Some(stream.server()),
            _ => None,
        }
    }

    pub fn stream_error(&self) -> Option<String> {
        match &self.inner {
            PlayerInner::Stream(s) => s.shared.mix.lock().ok()?.shown().queue.lock().ok()?.error.clone(),
            PlayerInner::Full(_) => None,
        }
    }

    pub fn toggle_pause(&self) -> bool {
        self.take_up();
        match &self.inner {
            PlayerInner::Full(f) => {
                let now = !f.playing.load(Ordering::Relaxed);
                f.playing.store(now, Ordering::Relaxed);
                now
            }
            PlayerInner::Stream(s) => {
                let now = !s.shared.playing.load(Ordering::Relaxed);
                s.shared.playing.store(now, Ordering::Relaxed);
                now
            }
        }
    }

    /// Stops the stream of a device while it is paused. An open one keeps the computer from sleeping, even in
    /// silence. Sound servers take care of that themselves.
    pub fn let_go(&self) {
        let (playing, gain, stream) = match &self.inner {
            PlayerInner::Full(f) => (f.playing.load(Ordering::Relaxed), &*f.gain, &f.stream),
            PlayerInner::Stream(s) => (s.shared.playing.load(Ordering::Relaxed), &s.shared.gain, &s.stream),
        };
        if playing || f32::from_bits(gain.load(Ordering::Relaxed)) > 0. || self.let_go.load(Ordering::Relaxed) {
            return;
        }
        if let Stream::Device { stream, .. } = stream {
            if stream.pause().is_err() {
                return;
            }
        }
        self.let_go.store(true, Ordering::Relaxed)
    }
    pub fn is_let_go(&self) -> bool {
        self.let_go.load(Ordering::Relaxed)
    }
    fn take_up(&self) {
        if !self.let_go.swap(false, Ordering::Relaxed) {
            return;
        }
        if let PlayerInner::Full(FullInner { stream: Stream::Device { stream, .. }, .. }) | PlayerInner::Stream(StreamInner { stream: Stream::Device { stream, .. }, .. }) = &self.inner {
            if stream.play().is_err() {
                self.lost.store(true, Ordering::Relaxed)
            }
        }
    }

    pub fn pause(&self) {
        match &self.inner {
            PlayerInner::Full(f) => f.playing.store(false, Ordering::Relaxed),
            PlayerInner::Stream(s) => s.shared.playing.store(false, Ordering::Relaxed),
        }
    }

    pub fn resume(&self) {
        self.take_up();
        match &self.inner {
            PlayerInner::Full(f) => f.playing.store(true, Ordering::Relaxed),
            PlayerInner::Stream(s) => s.shared.playing.store(true, Ordering::Relaxed),
        }
    }

    /// The song that is paused comes back within `time`, not as fast as after every pause.
    pub fn rise(&self, time: Duration) {
        if let PlayerInner::Stream(s) = &self.inner {
            s.shared.rise.store((1. / (time.as_secs_f32() * s.out_rate as f32).max(1.)).to_bits(), Ordering::Relaxed)
        }
    }

    /// Fades the current output to silence without cutting the waveform, then
    /// waits up to `wait` for the audio callback to reach zero gain.
    pub fn fade_out(&self, wait: Duration) {
        match &self.inner {
            PlayerInner::Full(f) => f.playing.store(false, Ordering::Relaxed),
            PlayerInner::Stream(s) => s.shared.playing.store(false, Ordering::Relaxed),
        }
        let start = Instant::now();
        while start.elapsed() < wait {
            let gain = match &self.inner {
                PlayerInner::Full(f) => f32::from_bits(f.gain.load(Ordering::Relaxed)),
                PlayerInner::Stream(s) => f32::from_bits(s.shared.gain.load(Ordering::Relaxed)),
            };
            if gain <= 0.001 {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
    }

    pub fn seek_ms(&self, ms: u64) -> Result<(), String> {
        // Not the frame before it, or the line of lyrics before this one would show up.
        let frames = |ms: u64, rate: u32| (ms * rate as u64).div_ceil(1000);
        if matches!(self.stream(), Stream::Away { .. }) {
            away::CLOCK.jumped()
        }
        match &self.inner {
            PlayerInner::Full(f) => {
                let total_out = f.src_frames * f.out_rate as u64 / f.src_rate as u64;
                let frame = frames(ms, f.out_rate).min(total_out);
                f.position.store(frame, Ordering::Relaxed);
                *f.heard.lock().map_err(|_| "audio position unavailable")? = Heard::new(frame);
                f.finished.store(false, Ordering::Relaxed);
                Ok(())
            }
            PlayerInner::Stream(s) => {
                let mut mix = s.shared.mix.lock().map_err(|_| "audio queue unavailable")?;
                let target = frames(ms, s.out_rate);
                let total = match mix.shown().duration_ms {
                    0 => target,
                    ms => ms * s.out_rate as u64 / 1000,
                };
                let target = target.min(total);
                mix.seek(target)?;
                s.shared.mixing.store(false, Ordering::Release);
                let mut heard = s.shared.heard.lock().map_err(|_| "audio position unavailable")?;
                *heard = Heard { round: heard.round, ..Heard::new(target) };
                s.shared.finished.store(false, Ordering::Relaxed);
                Ok(())
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod clicks {
    use super::*;
    use std::collections::HashMap;
    use std::sync::mpsc;

    pub(super) static TAPES: std::sync::LazyLock<Mutex<HashMap<String, Tape>>> = std::sync::LazyLock::new(Default::default);
    const RATE: u32 = 44_100;
    const TIMEOUT: Duration = Duration::from_secs(60);

    #[derive(Default)]
    pub(super) struct Tape {
        left: Vec<f32>,
        cue: Option<Cue>,
        /// The output waits for a decoder that is late, so a slow computer leaves no gaps.
        patient: bool,
        /// The frames where a blend had begun and was over, in turns.
        pub(super) blends: Vec<usize>,
    }

    struct Cue {
        frame: usize,
        reached: mpsc::Sender<usize>,
        resume: mpsc::Receiver<()>,
    }

    impl Tape {
        pub(super) fn extend(&mut self, buffer: &[f32]) {
            self.left.extend(buffer.iter().step_by(2).copied());
            if let Some(cue) = self.cue.take_if(|cue| self.left.len() >= cue.frame) {
                let _ = cue.reached.send(self.left.len());
                let _ = cue.resume.recv_timeout(TIMEOUT);
            }
        }
    }

    pub(super) fn wait_for_decoder(title: &str, shared: &StreamShared, samples: usize) {
        {
            let mut tapes = TAPES.lock().unwrap();
            let tape = tapes.entry(title.to_owned()).or_default();
            if shared.mixing.load(Ordering::Acquire) != (tape.blends.len() % 2 == 1) {
                tape.blends.push(tape.left.len())
            }
            if !tape.patient {
                return;
            }
        }
        let late = || {
            let Ok(mix) = shared.mix.lock() else { return false };
            let late = mix.song.queue.lock().is_ok_and(|q| q.samples.len() < samples && !q.eof && !q.stop);
            late
        };
        let start = Instant::now();
        while late() && start.elapsed() < TIMEOUT {
            thread::sleep(Duration::from_millis(1))
        }
    }

    /// Run a player command between two output buffers, after `ms` of recorded audio.
    /// The callback holds TAPES until the command returns, so don't read the tape in `command`.
    pub(super) fn after(title: &str, ms: usize, command: impl FnOnce()) -> usize {
        let (reached, recorded) = mpsc::channel();
        let (resume, paused) = mpsc::channel();
        {
            let mut tapes = TAPES.lock().unwrap();
            let tape = tapes.entry(title.to_owned()).or_default();
            let frame = tape.left.len() + RATE as usize * ms / 1000;
            tape.cue = Some(Cue { frame, reached, resume: paused });
        }
        let frames = recorded.recv_timeout(TIMEOUT).unwrap_or_else(|e| panic!("{title}: no audio callback: {e}"));
        command();
        resume.send(()).expect("audio callback timed out waiting for the command");
        frames
    }

    pub(super) fn heard(title: &str) -> Vec<f32> {
        TAPES.lock().unwrap()[title].left.clone()
    }

    pub fn wav(rate: u32, channels: u16, samples: impl Iterator<Item = f32>) -> StreamDecoder {
        ints(rate, channels, samples.map(|x| (x * 32_767.) as i16))
    }
    pub fn ints(rate: u32, channels: u16, samples: impl Iterator<Item = i16>) -> StreamDecoder {
        let samples: Vec<u8> = samples.flat_map(i16::to_le_bytes).collect();
        let mut wav = b"RIFF".to_vec();
        wav.extend((samples.len() as u32 + 36).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0");
        wav.extend(channels.to_le_bytes());
        wav.extend([rate, rate * 2 * channels as u32].map(u32::to_le_bytes).concat());
        wav.extend((channels * 2).to_le_bytes());
        wav.extend(b"\x10\0data");
        wav.extend((samples.len() as u32).to_le_bytes());
        wav.extend(samples);
        StreamDecoder::open(Box::new(std::io::Cursor::new(wav)), "wav").unwrap()
    }
    fn tone() -> impl Iterator<Item = f32> {
        (0..RATE * 4).map(|n| (n as f32 * std::f32::consts::TAU * 220. / RATE as f32).sin() * 0.9)
    }
    /// What a listener does to a song, while it is loud.
    fn listen(player: Player, title: &str) {
        after(title, 250, || player.seek_ms(2_003).unwrap());
        after(title, 200, || player.set_volume(0.2));
        after(title, 50, || player.set_volume(1.));
        after(title, 200, || player.pause());
        // Into the fade of the pause.
        after(title, 30, || player.seek_ms(1_001).unwrap());
        after(title, 200, || player.set_volume(0.));
        let muted = after(title, 50, || player.resume());
        after(title, 200, || {});
        let heard = heard(title);
        assert!(heard.iter().any(|x| *x > 0.85), "it was loud");
        let jump = heard.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0., f32::max);
        assert!(jump < 0.04, "a jump of {jump}, and the tone itself makes steps of 0.028");
        let rest = heard[muted..].iter().fold(0f32, |m, x| m.max(x.abs()));
        assert!(rest < 1e-3, "muted while paused, and still {rest} on");
    }

    #[test]
    fn nothing_a_listener_does_to_a_song_clicks() {
        listen(Player::play_decoder(wav(RATE, 1, tone()), 0, None, Default::default(), 1., "song").unwrap(), "song")
    }
    #[test]
    fn a_song_nobody_touches_arrives_bit_by_bit() {
        let title = "bits";
        let mut noise = 1u32;
        let song: Vec<i16> = (0..RATE)
            .map(|_| {
                noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (noise >> 16) as i16
            })
            .collect();
        TAPES.lock().unwrap().entry(title.to_owned()).or_default().patient = true;
        let out = Player::play_decoder(ints(RATE, 1, song.iter().copied()), 0, Some(&crate::exclusive_id(None)), Default::default(), 1., title).unwrap();
        assert_eq!(out.exclusive(), Some(Exclusive::Held { rate: RATE, bits: 24, volume: 1. }));
        after(title, 900, || {});
        let device = exclusive::Format { rate: RATE, channels: 1, room: 16, bits: 16, plain: false };
        // It fades in, so that nothing clicks when it goes on in the middle.
        let part = (FADE_SECS * RATE as f32) as usize + 10..RATE as usize * 8 / 10;
        let mut bytes = Vec::new();
        exclusive::Encoder::new().write(&heard(title)[part.clone()], &device, &mut bytes);
        let heard: Vec<i16> = bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        assert!(heard == song[part]);
    }
    #[test]
    fn an_output_that_is_taken_is_shared_and_says_so() {
        let play = |id: Option<&str>| Player::play_decoder(wav(RATE, 1, tone()), 0, id, Default::default(), 1., "taken").unwrap().exclusive();
        assert_eq!(play(Some(&crate::exclusive_id(Some("Speakers")))), Some(Exclusive::Refused(exclusive::Refusal::InUse)));
        assert_eq!(play(Some("Speakers")), None);
    }
    #[test]
    fn nor_to_the_voice_of_the_dj() {
        listen(Player::play_owned(tone().collect(), RATE, 1, None, Default::default(), 1., "voice").unwrap(), "voice")
    }

    #[test]
    fn a_song_comes_back_slowly_after_a_long_pause() {
        let title = "rise";
        TAPES.lock().unwrap().entry(title.to_owned()).or_default().patient = true;
        let out = Player::play_decoder(wav(RATE, 1, tone()), 0, None, Default::default(), 1., title).unwrap();
        after(title, 300, || out.pause());
        let from = after(title, 300, || {
            out.seek_ms(1_000).unwrap();
            out.rise(Duration::from_millis(600));
            out.resume()
        });
        after(title, 900, || {});
        let heard = heard(title);
        // The loudest of twenty milliseconds.
        let loud = |ms: usize| heard[from + RATE as usize * ms / 1000..][..RATE as usize / 50].iter().fold(0f32, |m, x| m.max(x.abs())) / 0.9;
        let [early, half, late] = [100, 300, 750].map(loud);
        assert!((0.08..0.3).contains(&early) && (0.4..0.65).contains(&half) && late > 0.98, "{early} {half} {late}");
        // The next pause is over as fast as ever.
        after(title, 20, || out.pause());
        let from = after(title, 300, || out.resume());
        after(title, 300, || {});
        let heard = clicks::heard(title);
        let rise = heard[from..].iter().position(|x| x.abs() > 0.85).unwrap() * 1000 / RATE as usize;
        assert!(rise < 200, "{rise} ms");
    }

    #[test]
    fn what_plays_is_seen_in_the_band_it_belongs_to() {
        let eq = Arc::new(EqShared::new());
        let mut bands = crate::Bands::default();
        let out = Player::play_decoder(wav(RATE, 1, tone()), 0, None, eq.clone(), 0., "bands").unwrap();
        let mut look = || bands.read(&eq, Instant::now());
        look();
        thread::sleep(Duration::from_millis(400));
        let seen = look().expect("it is heard, however low the volume is");
        assert!(seen.iter().any(|v| *v > 0.9), "{seen:?}");
        out.pause();
        thread::sleep(Duration::from_millis(400));
        look();
        thread::sleep(Duration::from_millis(100));
        assert_eq!(look(), None, "nothing comes in a pause");
    }
    #[test]
    fn a_song_changes_its_key_while_it_plays() {
        let title = "key";
        let song = || wav(RATE, 1, (0..RATE * 30).map(|n| (n as f64 * std::f64::consts::TAU * 220. / RATE as f64).sin() as f32 * 0.6));
        TAPES.lock().unwrap().entry(title.to_owned()).or_default().patient = true;
        let out = Player::play_decoder(song().transposed(7.), 0, None, Default::default(), 1., title).unwrap();
        // A tone goes through zero twice in every period.
        let hz = |from: usize| {
            let heard = heard(title);
            let part = &heard[from..from + RATE as usize / 5];
            assert!(part.iter().any(|x| *x > 0.5), "it is as loud as before");
            part.windows(2).filter(|w| (w[0] < 0.) != (w[1] < 0.)).count() as f32 * 2.5
        };
        let mut last = 7.;
        for semitones in [0., -5., 12., 0.] {
            let frame = after(title, 320, || {
                let at = out.position_ms();
                out.transpose(semitones, 0.);
                assert_eq!(out.position_ms(), at);
            });
            let there = |st: f32| 220. * (st / 12.).exp2();
            assert!((hz(frame - RATE as usize / 5) - there(last)).abs() < 8., "before {semitones}");
            // A slow computer needs a moment for the new key.
            let mut now = 0.;
            for _ in 0..20 {
                let end = after(title, 280, || {});
                now = hz(end - RATE as usize / 5);
                if (now - there(semitones)).abs() < 8. {
                    break;
                }
            }
            assert!((now - there(semitones)).abs() < 8., "after {semitones}: {now}");
            last = semitones
        }
        let mut place = 0;
        let end = after(title, 60, || place = out.position_ms());
        let heard = heard(title);
        // The place in the song did not move, so in its own key it is what it would have been there.
        let place = place * RATE as u64 / 1000;
        let as_recorded = |rest: u64| {
            (1..2000).all(|n| {
                let own = ((place + rest - n) as f64 * std::f64::consts::TAU * 220. / RATE as f64).sin() as f32 * 0.6;
                (own - heard[end - n as usize]).abs() < 0.03
            })
        };
        assert!((0..=RATE as u64 / 1000).any(as_recorded), "it is somewhere else in the song");
        let jump = heard.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0., f32::max);
        assert!(jump < 0.08, "a jump of {jump}, and the highest tone makes steps of 0.04");
        out.seek_ms(29_900).unwrap();
        let start = Instant::now();
        while !out.is_finished() {
            assert!(start.elapsed() < TIMEOUT, "it comes to its end");
            thread::sleep(Duration::from_millis(5))
        }
    }

    #[test]
    fn a_song_goes_slower_and_faster_while_it_plays() {
        let title = "slowed";
        let song = wav(RATE, 1, (0..RATE * 40).map(|n| (n as f64 * std::f64::consts::TAU * 220. / RATE as f64).sin() as f32 * 0.6));
        TAPES.lock().unwrap().entry(title.to_owned()).or_default().patient = true;
        let out = Player::play_decoder(song, 0, None, Default::default(), 1., title).unwrap();
        let hz = |from: usize| {
            let part = &heard(title)[from..from + RATE as usize / 5];
            part.windows(2).filter(|w| (w[0] < 0.) != (w[1] < 0.)).count() as f32 * 2.5
        };
        after(title, 300, || {});
        for (speed, way, there) in [(0.8, Way::Record, 176.), (0.8, Way::Music, 220.), (1.25, Way::Music, 220.), (1.25, Way::Record, 275.), (1., Way::Music, 220.)] {
            after(title, 40, || {
                let at = out.position_ms();
                out.set_tempo(speed, 1., way);
                assert!(out.position_ms().abs_diff(at) <= 1, "it goes on where it is");
            });
            let mut now = 0.;
            for _ in 0..20 {
                let end = after(title, 280, || {});
                now = hz(end - RATE as usize / 5);
                if (now - there).abs() < 8. {
                    break;
                }
            }
            assert!((now - there).abs() < 8., "{speed} {way:?}: {now}");
            // The place follows the speed, and a seek keeps it.
            let (mut from, mut to) = (0, 0);
            let a = after(title, 40, || from = out.position_ms());
            let b = after(title, 1_000, || to = out.position_ms());
            let went = (to - from) as f32 / ((b - a) as f32 * 1000. / RATE as f32);
            assert!((went - speed).abs() < 0.03, "{speed} {way:?}: {went}");
            after(title, 40, || out.seek_ms(3_000).unwrap());
            let end = after(title, 500, || {});
            now = hz(end - RATE as usize / 5);
            assert!((now - there).abs() < 8., "{speed} {way:?} after a seek: {now}");
        }
        let heard = heard(title);
        let jump = heard.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0., f32::max);
        assert!(jump < 0.06, "a jump of {jump}, and the highest tone makes steps of 0.024");
        out.set_tempo(1.4, 1., Way::Music);
        out.seek_ms(39_800).unwrap();
        let start = Instant::now();
        while !out.is_finished() {
            assert!(start.elapsed() < TIMEOUT, "it comes to its end");
            thread::sleep(Duration::from_millis(5))
        }
    }

    #[test]
    fn a_part_goes_around_without_a_gap() {
        let title = "around";
        // Every place of the song has a height of its own.
        let song = wav(RATE, 1, (0..RATE * 10).map(|n| n as f32 / (RATE * 10) as f32 * 0.8 + 0.1));
        TAPES.lock().unwrap().entry(title.to_owned()).or_default().patient = true;
        let out = Player::play_decoder(song, 0, None, Default::default(), 1., title).unwrap();
        after(title, 100, || out.seek_ms(2_000).unwrap());
        assert!(!out.go_around(Some((2_000, 2_050))), "too short");
        after(title, 300, || assert!(out.go_around(Some((2_000, 3_000)))));
        let mut at = Vec::new();
        let begin = after(title, 900, || at.push(out.position_ms()));
        for _ in 0..5 {
            after(title, 290, || at.push(out.position_ms()));
        }
        assert!(at.iter().all(|ms| (2_000..3_000).contains(ms)) && at.windows(2).any(|w| w[1] < w[0]), "{at:?}");
        let end = heard(title).len();
        let place = |x: f32| ((x - 0.1) / 0.8 * 10_000.) as i32;
        let heard = heard(title);
        let places: Vec<i32> = heard[begin..end].iter().map(|x| place(*x)).collect();
        assert!(places.iter().all(|ms| (1_990..3_010).contains(ms)), "never beside it, and never silent");
        let back: Vec<usize> = (100..places.len() - 100).filter(|n| places[n - 1] > 2_900 && places[*n] <= 2_900 ).collect();
        assert!(!back.is_empty());
        for pair in back.windows(2) {
            assert!(pair[1].abs_diff(pair[0]).abs_diff(RATE as usize) < 200, "a round is a second: {back:?}");
        }
        // It goes on after the part from where it is.
        after(title, 100, || assert!(out.go_around(None)));
        after(title, 1_500, || {});
        assert!(out.position_ms() > 3_000);
        // At another speed it goes around as well, and so it does at the very end of the song.
        out.set_tempo(1.25, 1., Way::Music);
        out.seek_ms(9_400).unwrap();
        assert!(out.go_around(Some((9_300, 10_000))));
        let mut least = u64::MAX;
        for _ in 0..8 {
            after(title, 200, || least = least.min(out.position_ms()));
            assert!((9_290..=10_000).contains(&out.position_ms()) && !out.is_finished());
        }
        assert!(least < 9_400, "{least}");
    }

    #[test]
    fn a_song_loses_its_voice_while_it_plays() {
        let title = "voice away";
        let tone = |hz: f64, n: u32| (n as f64 * std::f64::consts::TAU * hz / RATE as f64).sin() as f32;
        // The voice in the middle, and an instrument on each side.
        let song = || wav(RATE, 2, (0..RATE * 30).flat_map(move |n| [0.3 * tone(700., n) + 0.15 * tone(440., n), 0.3 * tone(700., n) + 0.15 * tone(1000., n)]));
        TAPES.lock().unwrap().entry(title.to_owned()).or_default().patient = true;
        let out = Player::play_decoder(song().without_voice(1.), 0, None, Default::default(), 1., title).unwrap();
        // How loud a tone is on the left.
        let loud = |hz: f64, from: usize| {
            let heard = heard(title);
            let (mut re, mut im) = (0f64, 0f64);
            for n in 0..RATE as usize / 5 {
                let (sin, cos) = (n as f64 * std::f64::consts::TAU * hz / RATE as f64).sin_cos();
                re += heard[from + n] as f64 * cos;
                im += heard[from + n] as f64 * sin
            }
            (re * re + im * im).sqrt() * 2. / (RATE as f64 / 5.)
        };
        // The first moment is there until the song has shown its sides.
        after(title, 600, || {});
        for amount in [1f32, 0., 0.5, 1.] {
            let there = 0.3 * (1. - amount as f64);
            let mut now = 0.;
            for _ in 0..20 {
                let end = after(title, 280, || {
                    let at = out.position_ms();
                    out.quiet_voice(amount, 0.);
                    assert_eq!(out.position_ms(), at);
                });
                now = loud(700., end - RATE as usize / 5);
                if (now - there).abs() < 0.02 {
                    break;
                }
            }
            assert!((now - there).abs() < 0.02, "{amount}: {now}");
            let end = after(title, 60, || {});
            assert!((loud(440., end - RATE as usize / 5) - 0.15).abs() < 0.01, "what is beside the middle stays");
        }
        assert!(!out.is_one_sided());
        // And in another key at the same time.
        out.transpose(12., 0.);
        let mut high = 0.;
        for _ in 0..20 {
            let end = after(title, 280, || {});
            high = loud(880., end - RATE as usize / 5);
            if high > 0.1 {
                break;
            }
        }
        assert!(high > 0.1, "an octave higher: {high}");
        let heard = heard(title);
        let jump = heard.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0., f32::max);
        assert!(jump < 0.09, "a jump of {jump}");
        out.seek_ms(29_900).unwrap();
        let start = Instant::now();
        while !out.is_finished() {
            assert!(start.elapsed() < TIMEOUT, "it comes to its end");
            thread::sleep(Duration::from_millis(5))
        }
    }

    #[test]
    fn the_position_is_what_is_heard_and_not_what_was_sent() {
        let (start, ms) = (Instant::now(), Duration::from_millis);
        let mut heard = Heard::default();
        // An output that keeps 80 ms, and takes 10 more every 10 ms.
        heard.took(48 * 80, 48 * 80, start, Some(ms(0)), 48_000);
        for n in 1..50 {
            heard.took(48 * (80 + 10 * n), 480, start + ms(10 * n), Some(ms(70)), 48_000);
            for later in [0, 4, 9] {
                let at = 10 * n + later;
                assert!(heard.frame(start + ms(at), 48_000).abs_diff(48 * at) <= 1, "{at} ms");
            }
        }
        // Paused, it comes to the end of what was sent and stays there.
        assert_eq!(heard.frame(start + ms(5000), 48_000), 48 * 570);
        // The old place is still heard for a while after a seek.
        heard = Heard::new(48 * 200);
        assert_eq!(heard.frame(start, 48_000), 48 * 200);
        heard.took(48 * 210, 480, start, Some(ms(90)), 48_000);
        assert_eq!([50, 90, 95, 100].map(|t| heard.frame(start + ms(t), 48_000) / 48), [200, 200, 205, 210]);
        // At twice the speed as much of the podcast is still to come as goes by meanwhile.
        heard = Heard { faster: 1., ..Heard::new(0) };
        heard.took(48 * 400, 480, start, Some(ms(90)), 48_000);
        assert_eq!([0, 50, 100].map(|t| heard.frame(start + ms(t), 48_000) / 48), [200, 300, 400]);
        // Another song begins at its own place.
        heard.took(48 * 5, 480, start + ms(10), Some(ms(90)), 48_000);
        assert_eq!(heard.frame(start + ms(20), 48_000), 48 * 5);
    }

    #[test]
    fn only_errors_that_end_the_stream_count_as_a_lost_device() {
        for (kind, lost) in [
            (cpal::ErrorKind::DeviceNotAvailable, true),
            (cpal::ErrorKind::StreamInvalidated, true),
            (cpal::ErrorKind::HostUnavailable, true),
            (cpal::ErrorKind::DeviceChanged, false),
            (cpal::ErrorKind::RealtimeDenied, false),
            (cpal::ErrorKind::Xrun, false),
        ] {
            let flag = Arc::new(AtomicBool::new(false));
            on_stream_error(&flag)(cpal::Error::new(kind));
            assert_eq!(flag.load(Ordering::Relaxed), lost, "{kind:?}");
        }
    }
}

#[cfg(test)]
mod blends {
    use super::clicks::{after, heard, wav};
    use super::*;
    use crate::{EqBlend, FilterBlend, VolumeBlend};

    const RATE: u32 = 44_100;

    fn blend(volume: VolumeBlend) -> Blend {
        Blend { leave_ms: 1000, enter_ms: 500, length_ms: 600, speed: 1., volume, eq: EqBlend::None, filter: FilterBlend::None, ..Default::default() }
    }
    fn wait(what: &str, done: impl Fn() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(60), "waited in vain: {what}");
            thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn live_edits_change_the_samples_without_a_second_handover() {
        let title = "live mix";
        // A's first beat is quieter than the rest. B gets louder after 2 seconds.
        let song = |at: u32, low, high| wav(RATE, 1, (0..RATE * 5).map(move |i| {
            if i < RATE * at / 1000 { low } else { high }
        }));
        let out = Player::play_decoder(song(700, 0.1, 0.3), 0, None, Default::default(), 1., title).unwrap();
        let mut b = Blend { leave_ms: 500, length_ms: 2400, ..blend(VolumeBlend::Cut) };
        assert!(out.blend_into(song(2000, 0.2, 0.4), 0, b));
        wait("handover", || out.take_handover());
        let edit = |b| {
            let frame = after(title, 80, || {
                let at = out.position_ms();
                assert!(out.update_blend(b, false));
                assert_eq!(out.position_ms(), at);
            });
            after(title, 60, || {});
            let tape = heard(title);
            assert!(!out.take_handover() && out.is_mixing());
            assert!(tape[frame..frame + 2000].windows(2).all(|p| (p[1] - p[0]).abs() < 0.01));
            tape[frame + 2000]
        };
        after(title, 300, || {});
        b.loop_ms = 100;
        assert!((edit(b) - 0.1).abs() < 0.01, "the loop reuses the first beat");
        b.loop_ms = 0;
        assert!((edit(b) - 0.3).abs() < 0.01);
        b.echo_ms = 60;
        b.echo_amount = 0.5;
        assert!((edit(b) - 0.45).abs() < 0.01, "the delay is already warm");
        b.echo_amount = 0.;
        b.volume = VolumeBlend::Overlap;
        assert!((edit(b) - 0.5).abs() < 0.01);
        b.enter_ms = 1800;
        b.speed = 1.05;
        let before = out.position_ms();
        assert!(out.update_blend(b, false));
        wait("retimed song", || out.position_ms() > before + 1200);
        after(title, 100, || {});
        let tape = heard(title);
        assert!((tape.last().unwrap() - 0.7).abs() < 0.03, "last frame: {:?}", tape.last());
        assert!(tape[tape.len() - 4410..].iter().all(|&x| x > 0.45), "no silent gap");
        assert!(out.bypass_blend());
        after(title, 70, || {});
        assert!((heard(title).last().unwrap() - 0.4).abs() < 0.03);
        assert!(out.update_blend(b, false));
        after(title, 70, || {});
        assert!((heard(title).last().unwrap() - 0.7).abs() < 0.03);
        out.finish_blend();
        after(title, 70, || {});
        assert!(!out.take_handover() && !out.is_mixing());
        assert!((heard(title).last().unwrap() - 0.4).abs() < 0.03);
    }

    #[test]
    fn moving_a_loop_keeps_its_phase_and_the_dry_playhead() {
        let title = "live loop";
        let period = RATE / 10;
        let wave = |i: u32| 0.4 + 0.1 * (std::f32::consts::TAU * i as f32 / period as f32).sin();
        let a = wav(RATE, 1, (0..RATE * 7).map(|i| match i.checked_sub(RATE) {
            Some(j) if j < period => wave(j),
            Some(_) => 0.6,
            None => 0.2,
        }));
        let out = Player::play_decoder(a, 0, None, Default::default(), 1., title).unwrap();
        let mut b = Blend { leave_ms: 500, length_ms: 4000, loop_ms: 100, ..blend(VolumeBlend::Cut) };
        assert!(out.blend_into(wav(RATE, 1, (0..RATE * 7).map(|_| 0.)), 0, b));
        wait("handover", || out.take_handover());
        after(title, 350, || {});
        let start = after(title, 10, || {
            for i in 1..=20 {
                b.leave_ms = 500 + i * 25;
                assert!(out.update_blend(b, false));
            }
        });
        let mut elapsed = 0;
        let end = after(title, 220, || elapsed = out.position_ms() - b.enter_ms);
        let tape = heard(title);
        assert!(tape[start..end].iter().all(|x| *x > 0.1));
        let clock = elapsed * u64::from(RATE) / 1000;
        for i in 1..=period {
            let phase = (clock as u32 - i) % period;
            if phase > RATE / 200 {
                let sample = tape[end - i as usize];
                assert!((sample - wave(phase)).abs() < 0.03, "phase {phase}, heard {sample}");
            }
        }
        b.loop_ms = 0;
        assert!(out.update_blend(b, false));
        after(title, 80, || {});
        assert!((heard(title).last().unwrap() - 0.6).abs() < 0.03);
        assert!(out.is_mixing() && !out.take_handover());
    }

    #[test]
    fn two_songs_at_another_tempo_stay_on_the_beat() {
        // A short sound every half second, from 100 ms on.
        let beats = |hz: f32| wav(RATE, 1, (0..RATE * 20).map(move |i| match (i + RATE / 2 - RATE / 10) % (RATE / 2) {
            n if n < RATE / 100 => (n as f32 * std::f32::consts::TAU * hz / RATE as f32).sin() * 0.6,
            _ => 0.,
        }));
        thread::scope(|scope| {
            for later in [false, true] {
                scope.spawn(move || {
                    let title = &format!("beats {later}");
                    let [a, b] = [beats(900.), beats(1500.)];
                    let (a, b) = if later { (a, b) } else { (a.paced(1.25, Way::Music), b.paced(0.8, Way::Music)) };
                    let out = Player::play_decoder(a, 0, None, Default::default(), 1., title).unwrap();
                    let blend = Blend { leave_ms: 2000, enter_ms: 500, length_ms: 2000, bars: 1, ..blend(VolumeBlend::Overlap) };
                    assert!(out.blend_into(b, 0, blend));
                    if later {
                        out.set_tempo(1.25, 0.8, Way::Music);
                    }
                    let blends = || super::clicks::TAPES.lock().unwrap().get(title).map_or(vec![], |tape| tape.blends.clone());
                    wait("the end of the blend", || blends().len() == 2);
                    let [from, to] = blends()[..] else { unreachable!() };
                    assert!((to - from).abs_diff(RATE as usize * 8 / 5) < RATE as usize / 50, "it lasts as long as its beats: {}", to - from);
                    // Both sound together, 400 ms from one time to the next. Far from its own tempo
                    // a sound comes up to 10 ms early or late.
                    let wrong = |tape: &[f32], step: usize| {
                        let loud: Vec<usize> = (0..tape.len()).filter(|n| tape[*n].abs() > 0.2).collect();
                        let off = |n: &&usize| (**n - loud[0]) % step;
                        let wrong = loud.iter().find(|n| (RATE as usize / 40..step - RATE as usize / 66).contains(&off(n)));
                        (loud.len() < 400 || wrong.is_some()).then(|| format!("{title}, every {step}: {} loud, {:?}", loud.len(), wrong.map(|n| off(&n))))
                    };
                    assert_eq!(wrong(&heard(title)[from + 4000..to - 2000], RATE as usize * 2 / 5), None);
                    // It does not have to wait until the song is back at its own tempo. A slow computer
                    // needs a moment.
                    after(title, 0, || out.set_tempo(1.5, 1., Way::Music));
                    after(title, 200, || {});
                    let mut off = None;
                    for _ in 0..4 {
                        let end = after(title, 1200, || {});
                        off = wrong(&heard(title)[end - RATE as usize * 6 / 5..end], RATE as usize / 3);
                        if off.is_none() {
                            break;
                        }
                    }
                    assert_eq!(off, None);
                    let (mut place, mut gone) = (0, 0);
                    let start = after(title, 0, || place = out.position_ms());
                    let end = after(title, 1000, || gone = out.position_ms() - place);
                    let should = (end - start) as u64 * 1500 / u64::from(RATE);
                    assert!(gone.abs_diff(should) < 100, "{gone} of {should} ms");
                });
            }
        });
    }

    #[test]
    fn the_incoming_song_starts_on_the_right_frame() {
        // Same format, and another rate with other channels.
        for (rate, channels) in [(RATE, 1), (48_000, 2)] {
            let title = format!("impulses {rate}");
            let impulse = |rate: u32, channels: u32, ms: u32| {
                (0..rate * 3 * channels).map(move |n| if n / channels == rate / 1000 * ms { 0.8 } else { 0. })
            };
            // At 44.1 kHz a millisecond is no whole number of frames, so `rate / 1000 * ms` is a bit early.
            let first = wav(RATE, 1, impulse(RATE, 1, 700));
            let player = Player::play_decoder(first, 0, None, Default::default(), 1., &title).unwrap();
            assert!(player.blend_into(wav(rate, channels, impulse(rate, channels as u32, 800)), 0, blend(VolumeBlend::Overlap)));
            wait("the start of the blend", || player.take_handover());
            wait("the end of the blend", || !player.is_mixing());
            let heard = heard(&title);
            let peaks: Vec<usize> = (1..heard.len() - 1)
                .filter(|&n| heard[n] > 0.3 && heard[n] >= heard[n - 1] && heard[n] > heard[n + 1])
                .collect();
            assert_eq!(peaks.len(), 2, "{peaks:?}");
            // 1000 ms - the first impulse, + the second one - 500 ms.
            let second = (rate / 1000 * 800) as f64 * RATE as f64 / rate as f64;
            let expected = 44_100. - (44 * 700) as f64 + second - 22_050.;
            let distance = (peaks[1] - peaks[0]) as f64;
            assert!((distance - expected).abs() <= 1., "{distance} instead of {expected}");
        }
    }

    #[test]
    fn nothing_clicks_during_a_blend() {
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Then {
            Listen,
            Pause,
            SeekEarly,
            SeekLate,
            EndEarly,
        }
        let play = |volume: VolumeBlend, then: Then| {
            let title = format!("{volume:?} {then:?}");
            let tone = |hz: f32, ms: u32| {
                (0..RATE * ms / 1000).map(move |n| (n as f32 * std::f32::consts::TAU * hz / RATE as f32).sin() * 0.45)
            };
            let first = wav(RATE, 1, tone(220., if then == Then::EndEarly { 1201 } else { 4000 }));
            let second = wav(RATE, 1, tone(330., 3000));
            let player = Player::play_decoder(first, 4000, None, Default::default(), 1., &title).unwrap();
            let blend = Blend { eq: EqBlend::BassSwap, filter: FilterBlend::LowPass, ..blend(volume) };
            assert!(player.blend_into(second, 0, blend));
            wait("the start", || player.is_mixing());
            match then {
                Then::Listen | Then::EndEarly => {}
                Then::Pause => {
                    after(&title, 100, || player.pause());
                    after(&title, 250, || {});
                    let at = player.position_ms();
                    after(&title, 50, || {});
                    assert!(player.is_mixing() && player.position_ms() == at, "both wait");
                    player.resume();
                }
                Then::SeekEarly | Then::SeekLate => {
                    let (delay, target) = if then == Then::SeekEarly { (100, 2010) } else { (400, 1510) };
                    after(&title, delay, || {
                        assert!(player.is_mixing() && player.take_handover(), "{title}");
                        player.seek_ms(target).unwrap();
                        assert!(!player.is_mixing());
                        assert_eq!((player.total_ms(), player.position_ms()), (3000, target));
                    });
                }
            }
            wait("the end", || !player.is_mixing());
            if matches!(then, Then::Listen | Then::Pause | Then::EndEarly) {
                assert!(player.take_handover() && player.total_ms() == 3000);
            }
            after(&title, 250, || {});
            let heard = heard(&title);
            assert!(heard[heard.len() - 2000..].iter().any(|x| *x > 0.4), "{title}: it goes on");
            let jump = heard.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0., f32::max);
            assert!(jump < 0.045, "{title}: a jump of {jump}, and both tones together make steps of 0.036");
        };
        // Each case also runs an output thread and two decoders.
        for batch in VolumeBlend::ALL.chunks(2) {
            thread::scope(|scope| {
                for &volume in batch {
                    for then in [Then::Listen, Then::Pause, Then::SeekEarly, Then::SeekLate, Then::EndEarly] {
                        scope.spawn(move || play(volume, then));
                    }
                }
            });
        }
    }

    fn start(reader: StreamDecoder, tempo: Option<Tempo>) -> Arc<Song> {
        let song = Arc::new(Song::of(&reader, RATE, 1, reader.duration_ms));
        if let Some(tempo) = tempo {
            let mut q = song.queue.lock().unwrap();
            (q.pace, q.way) = (tempo.rest(), tempo.way);
            (q.tempo, q.generation) = (tempo, 1);
        }
        let ours = song.clone();
        thread::spawn(move || run_stream_producer(reader, song, RATE, 1));
        wait("the decoder", || ours.queue.lock().unwrap().is_ready());
        ours
    }
    #[test]
    fn a_record_moves_the_pitch_with_the_speed() {
        let tone = (0..RATE * 8).map(|n| (n as f64 * std::f64::consts::TAU * 220. / RATE as f64).sin() as f32 * 0.5);
        for pace in [0.5, 1.25] {
            let song = start(wav(RATE, 1, tone.clone()), Some(Tempo::steady(0, pace, Way::Record)));
            let mut mix = Mix::new(song.clone(), 1);
            let mut blender = Blender::new(RATE, 1);
            let out = play(&mut mix, &mut blender, (RATE as f32 * 0.8) as usize);
            let ups = out.windows(2).filter(|w| w[0] < 0. && w[1] >= 0.).count() as f32;
            let measured = ups * RATE as f32 / out.len() as f32;
            assert!((mix.position() as f64 - 0.8 * RATE as f64 * pace as f64).abs() < 100., "{pace}: {}", mix.position());
            assert!((measured - 220. * pace).abs() < 6., "{pace}: {measured} Hz at {}", mix.position());
        }
    }

    #[test]
    fn speech_goes_faster_from_where_it_is() {
        let tone = || (0..RATE * 20).map(|n| (n as f32 * std::f32::consts::TAU * 220. / RATE as f32).sin() * 0.5);
        let song = start(wav(RATE, 1, tone()), None);
        let mut mix = Mix::new(song.clone(), 1);
        let mut blender = Blender::new(RATE, 1);
        let ready = |song: &Arc<Song>| wait("the decoder", || song.queue.lock().unwrap().is_ready());
        play(&mut mix, &mut blender, RATE as usize);
        for (pace, from) in [(2., 1.), (0.5, 3.), (1., 3.5)] {
            assert!(mix.set_pace(pace));
            ready(&song);
            assert!((mix.position() as f64 / RATE as f64 - from).abs() < 0.001, "it goes on at the same place");
            let out = play(&mut mix, &mut blender, RATE as usize);
            let ups = out[2000..].windows(2).filter(|w| w[0] < 0. && w[1] >= 0.).count() as f64 * RATE as f64 / (out.len() - 2000) as f64;
            assert!((ups - 220.).abs() < 5., "{pace}: {ups} Hz");
            assert!((mix.position() as f64 / RATE as f64 - from - pace as f64).abs() < 0.001, "{pace}: {}", mix.position());
        }
        // A seek keeps the speed.
        assert!(mix.set_pace(1.5));
        mix.seek(10 * RATE as u64).unwrap();
        ready(&song);
        play(&mut mix, &mut blender, RATE as usize);
        assert!((mix.position() as f64 / RATE as f64 - 11.5).abs() < 0.001);
    }
    #[test]
    fn a_song_changes_its_tempo_while_it_plays() {
        let tone = (0..RATE * 40).map(|n| (n as f32 * std::f32::consts::TAU * 220. / RATE as f32).sin() * 0.5);
        let song = start(wav(RATE, 1, tone), None);
        let mut mix = Mix::new(song.clone(), 1);
        let mut blender = Blender::new(RATE, 1);
        let there = |pace: f32| wait("the new tempo", || {
            let q = song.queue.lock().unwrap();
            q.tempo.rest() == pace && !q.retiming && q.samples.len() > RATE as usize / 2
        });
        play(&mut mix, &mut blender, RATE as usize);
        for pace in [1.2, 0.7, 1.] {
            let from = mix.position();
            song.set_tempo(pace, Way::Music);
            there(pace);
            assert!(mix.position().abs_diff(from) <= 1, "it goes on at the same place");
            let out = play(&mut mix, &mut blender, RATE as usize);
            assert!((mix.position() as f32 - from as f32 - pace * RATE as f32).abs() < 3.);
            let ups = out.windows(2).filter(|w| w[0] < 0. && w[1] >= 0.).count();
            assert!(ups.abs_diff(220) < 3, "{pace}: {ups} Hz");
            let quiet = out.chunks(441).map(|c| c.iter().fold(0f32, |m, x| m.max(x.abs()))).fold(f32::MAX, f32::min);
            assert!(quiet > 0.45, "{pace}: as quiet as {quiet}");
        }
        // A slider sends more of them than a decoder can follow.
        for n in 1..=100 {
            song.set_tempo(1. + n as f32 * 0.004, Way::Music);
            play(&mut mix, &mut blender, 220);
        }
        there(1.4);
        // A seek keeps the tempo, and so does another key.
        mix.seek(30 * RATE as u64).unwrap();
        wait("the decoder", || song.queue.lock().unwrap().is_ready());
        song.queue.lock().unwrap().retune(Turn { shift: 12., voice: 0. });
        song.wake.notify_one();
        wait("the new key", || !song.queue.lock().unwrap().retiming);
        let out = play(&mut mix, &mut blender, RATE as usize);
        assert!((mix.position() as f32 - 31.4 * RATE as f32).abs() < 3.);
        let ups = out[4410..].windows(2).filter(|w| w[0] < 0. && w[1] >= 0.).count();
        assert!(ups.abs_diff(396) < 4, "{ups} in 0.9 seconds");
        // The end is where it was.
        mix.seek(39 * RATE as u64).unwrap();
        wait("the end", || song.queue.lock().unwrap().eof);
        let left = song.queue.lock().unwrap().samples.len();
        assert!(left.abs_diff((RATE as f32 / 1.4) as usize) < 5, "{left} frames");
    }
    /// Plays without a clock.
    fn play(mix: &mut Mix, blender: &mut Blender, frames: usize) -> Vec<f32> {
        let mut out = vec![0.; frames];
        let mut done = 0;
        let start = Instant::now();
        while done < frames {
            assert!(start.elapsed() < Duration::from_secs(10), "the decoder never came");
            match mix.fill(&mut out[done..], blender) {
                0 => thread::sleep(Duration::from_millis(1)),
                n => done += n,
            }
        }
        out
    }
    fn next(song: Arc<Song>, blend: Blend) -> Next {
        Next { song, planned: blend, blend, paces: [1.; 2], leave: 44_100, length: 22_050, at: 0, wait_for_input: false, bypassed: false, heard: false }
    }

    #[test]
    fn the_position_in_the_song_is_right_at_another_speed_and_the_old_song_is_freed() {
        // The sound itself tells where it is from.
        let count = |rate: u32, secs: u32| (0..rate * secs).map(|n| (n % 30_000) as f32 / 32_767. + 1e-5);
        for rate in [RATE, 48_000] {
            let first = start(wav(RATE, 1, count(RATE, 3)), None);
            let old = Arc::downgrade(&first);
            let mut mix = Mix::new(first, 1);
            let mut blender = Blender::new(RATE, 1);
            let song = start(wav(rate, 1, count(rate, 20)), Some(Tempo::matched(22_050, 1.05, [1.; 2], Way::Music, 22_050, RATE)));
            mix.next = Some(next(song, blend(VolumeBlend::Cut)));
            play(&mut mix, &mut blender, 44_100 + 12_000);
            assert!(mix.is_mixing() && mix.handovers == 1);
            assert!(mix.position().abs_diff(22_050 + 12_600) <= 1);
            for _ in 0..1100 {
                let expected = {
                    let q = mix.shown().queue.lock().unwrap();
                    q.tempo.position(q.played) * rate as f64 / RATE as f64 % 30_000.
                };
                let heard = play(&mut mix, &mut blender, 441)[0] as f64 * 32_767.;
                if expected < 29_998. && expected > 1. {
                    assert!((heard - expected).abs() < 1., "at {heard}, not at {expected}");
                }
            }
            assert!(!mix.is_mixing() && mix.next.is_none());
            // Half a second at 1.05 and eight that come down from there: 0.025 + 0.2 seconds ahead.
            let played = 12_000 + 1100 * 441;
            assert!(mix.position().abs_diff(22_050 + played + RATE as u64 * 225 / 1000) <= 1);
            wait("the old song to be freed", || old.strong_count() == 0);
        }
    }

    /// A song in which every frame says where it is.
    fn counted() -> StreamDecoder {
        clicks::ints(1000, 1, (0..20_000i32).map(|n| n as i16))
    }
    #[test]
    fn a_song_jumps_on_the_frame_and_its_position_goes_with_it() {
        let song = Arc::new(Song::of(&counted(), 1000, 1, 20_000));
        let (queue, producer) = (song.clone(), thread::spawn({ let song = song.clone(); move || run_stream_producer(counted(), song, 1000, 1) }));
        let mut mix = Mix::new(song, 1);
        let mut blender = Blender::new(1000, 1);
        let mut play = |frames: usize| {
            let mut out = Vec::new();
            while out.len() < frames {
                let mut part = vec![0.; (frames - out.len()).min(100)];
                let count = mix.fill(&mut part, &mut blender);
                out.extend_from_slice(&part[..count]);
                if count == 0 {
                    thread::sleep(Duration::from_millis(1))
                }
            }
            let place = mix.position();
            (out.into_iter().map(|x| (x * 32_768.).round() as u64).collect::<Vec<_>>(), place)
        };
        let set = |leaps: &[Leap], more: bool| {
            queue.queue.lock().unwrap().set_leaps(leaps, more);
            queue.wake.notify_one();
            wait("the new way", || !queue.queue.lock().unwrap().retiming)
        };
        // Two seconds of it are decoded by then, and must not be heard.
        let (_, at) = play(1000);
        assert_eq!(at, 1000);
        set(&[Leap { from: 1500., to: 500. }, Leap { from: 1200., to: 9000. }], false);
        let (heard, at) = play(400);
        assert!(heard.iter().enumerate().all(|(n, x)| *x == 1000 + n as u64) && at == 1400);
        let (heard, at) = play(300);
        assert_eq!((heard[99 - 14], heard[100], heard[299], at), (1485, 500, 699, 700));
        assert_eq!(queue.queue.lock().unwrap().taken, 1);
        // Another key makes it decode once more from here, and the next jump is still to come.
        queue.queue.lock().unwrap().retune(Turn { voice: 0.001, ..Turn::default() });
        queue.wake.notify_one();
        wait("the other key", || !queue.queue.lock().unwrap().retiming);
        let (heard, at) = play(1000);
        assert_eq!((heard[0], heard[485], heard[500], at), (700, 1185, 9000, 9500));
        assert_eq!(queue.queue.lock().unwrap().taken, 2);
        // More of them can come, as long as they are further ahead than what is decoded, and all can be taken back.
        set(&[Leap { from: 13_000., to: 3000. }], true);
        let (heard, at) = play(4000);
        assert_eq!((heard[0], heard[3485], heard[3500], at), (9500, 12_985, 3000, 3500));
        set(&[Leap { from: 4000., to: 100. }], false);
        set(&[], false);
        let (heard, at) = play(1000);
        assert_eq!((heard[0], heard[999], at), (3500, 4499, 4500));
        queue.stop();
        drop((queue, mix));
        producer.join().unwrap();
    }
    /// The frames of a jump are counted in the file, the place of the song in what is heard, and both go together at
    /// any speed.
    #[test]
    fn a_faster_song_jumps_where_it_should() {
        // Each place has a height of its own. The jump goes from 6 s back to 2 s.
        let song = || clicks::ints(RATE, 1, (0..RATE * 10).map(|n| (n / 20) as i16));
        for way in [Way::Record, Way::Music] {
            let song = song().paced(1.25, way);
            let one = Arc::new(Song::of(&song, RATE, 1, RATE as u64 * 10));
            let (queue, producer) = (one.clone(), thread::spawn({ let one = one.clone(); move || run_stream_producer(song, one, RATE, 1) }));
            let mut mix = Mix::new(one, 1);
            let mut blender = Blender::new(RATE, 1);
            wait("the speed", || queue.queue.lock().unwrap().is_ready());
            queue.queue.lock().unwrap().set_leaps(&[Leap { from: 6_000., to: 2_000. }], false);
            queue.wake.notify_one();
            wait("the way", || !queue.queue.lock().unwrap().retiming);
            // 4.8 s at that speed are the six before the jump.
            play(&mut mix, &mut blender, RATE as usize * 9 / 2);
            assert!((mix.position() as f64 / RATE as f64 - 5.625).abs() < 0.01, "{way:?}: {}", mix.position());
            assert_eq!(queue.queue.lock().unwrap().taken, 0);
            let out = play(&mut mix, &mut blender, RATE as usize);
            let place = mix.position() as f64 / RATE as f64;
            assert!((place - 2.875).abs() < 0.05, "{way:?}: {place}");
            assert_eq!(queue.queue.lock().unwrap().taken, 1);
            if way == Way::Record {
                let heard = out[out.len() - 1] as f64 * 32_768. * 20. / RATE as f64;
                assert!((heard - place).abs() < 0.02, "it says {place} and sounds like {heard}")
            }
            queue.stop();
            drop((queue, mix));
            producer.join().unwrap();
        }
    }
    #[test]
    fn the_position_changes_when_the_jump_is_heard() {
        let (now, half) = (Instant::now(), Duration::from_millis(500));
        let mut h = Heard::new(4000);
        // A second is given out, half a second before its turn. In its middle the song goes from 4500 back to 1000.
        h.took(1500, 1000, now, Some(half), 1000);
        h.leapt(500, -3500., 1000);
        let at = |ms: u64| h.frame(now + Duration::from_millis(ms), 1000);
        assert_eq!([at(500), at(900), at(1001), at(1200), at(1500)], [4000, 4400, 1001, 1200, 1500]);
    }
    #[test]
    fn of_a_song_that_is_cut_off_only_the_echo_of_its_last_beat_rings_out() {
        // The last fifth of a second is loud, and the song would go on.
        let first = start(wav(RATE, 1, (0..RATE * 3).map(|n| if n >= 35_280 { 0.4 } else { 0.1 })), None);
        let second = start(wav(RATE, 1, (0..RATE * 3).map(|_| 0.)), Some(Tempo::normal(0)));
        let mut mix = Mix::new(first, 1);
        let mut blender = Blender::new(RATE, 1);
        // Of an echo that sounded before nothing is left.
        blender.hear(&[1.; 30_000], 1, true);
        let tail = Blend { tail: true, echo_ms: 400, echo_amount: 0.5, echo_feedback: 0.5, ..blend(VolumeBlend::Smooth) };
        mix.next = Some(Next { length: 66_150, ..next(second, tail) });
        let out = play(&mut mix, &mut blender, 44_100 + 66_150);
        let at = |ms: usize| out[44_100 + ms * 441 / 10];
        assert!((out[44_099] - 0.4).abs() < 1e-3 && mix.handovers == 1);
        for (ms, level) in [(100, 0.05), (300, 0.2), (500, 0.025), (700, 0.1), (900, 0.0125), (1100, 0.05)] {
            assert!((at(ms) - level).abs() < 1e-3, "{} after {ms} ms", at(ms))
        }
        assert!(at(1499).abs() < 1e-3, "and it is gone at the end");
    }

    #[test]
    fn songs_are_evened_out_and_a_blend_goes_from_one_gain_to_the_other() {
        let flat = |x: f32, level: f32| wav(RATE, 1, (0..RATE * 4).map(move |_| x)).levelled(level);
        let (first, second) = (start(flat(0.4, 0.5), None), start(flat(0.1, 2.), Some(Tempo::normal(0))));
        let mut mix = Mix::new(first, 1);
        let mut blender = Blender::new(RATE, 1);
        mix.next = Some(next(second.clone(), blend(VolumeBlend::Cut)));
        let out = play(&mut mix, &mut blender, 44_100 + 30_000);
        assert!(mix.handovers == 1 && !mix.is_mixing());
        assert!(out.iter().all(|x| (x - 0.2).abs() < 0.001), "{:?}", out.iter().find(|x| (**x - 0.2).abs() >= 0.001));
        // Another gain while it plays is reached without a step.
        second.queue.lock().unwrap().gain = 1.;
        let out = play(&mut mix, &mut blender, RATE as usize * 2);
        assert!(out.windows(2).all(|w| (w[0] - w[1]).abs() < 0.0002), "it glides");
        assert_eq!(*out.last().unwrap(), 3276. / 32_768., "and leaves the samples alone at the end");
    }

    #[test]
    fn every_song_has_a_level_of_its_own_also_while_two_of_them_sound() {
        let flat = |level: f32| wav(RATE, 1, (0..RATE * 6).map(|_| level));
        let first = start(flat(0.5), None);
        let second = start(flat(0.1), Some(Tempo::normal(0)));
        for (song, gain) in [(&first, 0.4), (&second, 2.)] {
            let mut q = song.queue.lock().unwrap();
            (q.gain, q.level) = (gain, gain);
        }
        let mut mix = Mix::new(first, 1);
        mix.next = Some(next(second, blend(VolumeBlend::Linear)));
        let mut blender = Blender::new(RATE, 1);
        // Both come out at 0.2, and so does what they make together.
        let heard = play(&mut mix, &mut blender, 44_100 + 22_050 + 4410);
        assert!(mix.handovers == 1 && mix.next.is_none());
        assert!(heard.iter().all(|x| (x - 0.2).abs() < 1e-3), "{:?}", heard.iter().find(|x| (*x - 0.2).abs() >= 1e-3));
        // A change comes slowly, and stays.
        mix.song.queue.lock().unwrap().gain = 1.;
        let heard = play(&mut mix, &mut blender, 66_150);
        let step = heard.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0., f32::max);
        assert!(step < 1e-5 && heard[4410] > 0.18, "{step}");
        assert!((heard[66_149] - 0.1).abs() < 1e-3, "{}", heard[66_149]);
        mix.song.stop();
    }

    #[test]
    fn a_seek_drops_one_song_and_a_place_that_was_missed_starts_none() {
        let silence = || wav(RATE, 1, (0..RATE * 4).map(|_| 0.));
        let mut blender = Blender::new(RATE, 1);
        for (played, stays) in [(44_200, 1), (44_100 + 11_100, 1)] {
            let songs = [start(silence(), None), start(silence(), Some(Tempo::normal(0)))];
            let weak = songs.each_ref().map(Arc::downgrade);
            let [first, second] = songs;
            let mut mix = Mix::new(first, 1);
            mix.next = Some(next(second, blend(VolumeBlend::Smooth)));
            play(&mut mix, &mut blender, played);
            assert!(mix.is_mixing());
            mix.seek(60_000).unwrap();
            assert!(mix.next.is_none() && mix.position() == 60_000);
            assert!(std::ptr::eq(weak[stays].as_ptr(), &*mix.song));
            wait("the other song to be freed", || weak[1 - stays].strong_count() == 0);
            mix.song.stop();
        }
        // Behind the place, and with a decoder that brings nothing.
        let mut mix = Mix::new(start(silence(), None), 1);
        mix.next = Some(next(start(silence(), Some(Tempo::normal(0))), blend(VolumeBlend::Smooth)));
        mix.seek(44_110).unwrap();
        play(&mut mix, &mut blender, 30_000);
        assert!(!mix.is_mixing() && mix.position() == 74_110);
        mix.seek(40_000).unwrap();
        mix.next = Some(next(Arc::new(Song::new(RATE, 1, 4000, Turn::default())), blend(VolumeBlend::Smooth)));
        play(&mut mix, &mut blender, 30_000);
        assert!(!mix.is_mixing() && mix.handovers == 0 && mix.position() == 70_000);
    }
}

#[test]
fn the_slider_goes_down_like_the_one_of_spotify() {
    assert_eq!((amplitude(0.), amplitude(1.), amplitude(9.)), (0., 1., 1.));
    assert!((amplitude(0.2) - 0.01).abs() < 1e-6 && (amplitude(0.6) - 0.1).abs() < 1e-6);
}

#[test]
fn a_cut_in_the_sound_does_not_click() {
    let tone = |n: usize| (n as f32 * std::f32::consts::TAU * 220. / 44_100.).cos();
    let mut splice = Splice::new(1, 44_100);
    let mut heard = Vec::new();
    let mut play = |splice: &mut Splice, x: f32| {
        let mut frame = [x];
        splice.frame(&mut frame);
        heard.push(frame[0])
    };
    (0..801).for_each(|n| play(&mut splice, tone(n)));
    // The decoder is late, and then goes on somewhere else.
    splice.cut();
    (0..400).for_each(|_| play(&mut splice, 0.));
    splice.cut();
    let step = 1. / (FADE_SECS * 44_100.);
    (0..8000).for_each(|n| play(&mut splice, tone(n + 57) * (n as f32 * step).min(1.)));
    let jump = heard.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0., f32::max);
    assert!(jump < 0.04, "a jump of {jump}, and the tone itself makes steps of 0.03");
    assert!(heard.iter().all(|x| x.abs() <= 1.), "and nothing gets louder than the music");
    assert_eq!(*heard.last().unwrap(), tone(8056), "after that the music is untouched");
}

#[cfg(test)]
#[cfg(test)]
mod channel_tests {
    use super::*;

    #[test]
    fn a_local_six_channel_wav_keeps_the_center_in_stereo() {
        let frame = [0., 0., 0.5, 0., 0., 0.];
        let decoder = clicks::wav(48000, 6, frame.into_iter().cycle().take(6 * 1024));
        assert_eq!(decoder.channels, 6);
        let taps = output_taps(decoder.channels, 2);
        let side = |i: usize| taps[i].sample(|channel| decoder.samples()[channel]);
        assert!(side(0) > 0.);
        assert_eq!(side(0), side(1));
    }

    #[test]
    fn surround_reaches_stereo_and_mono_without_the_subwoofer() {
        let stereo = output_taps(6, 2);
        let mono = output_taps(6, 1);
        for channel in 0..6 {
            let sample = |i| if i == channel { 1. } else { 0. };
            let left = stereo[0].sample(sample);
            let right = stereo[1].sample(sample);
            assert_eq!(left > 0., matches!(channel, 0 | 2 | 4));
            assert_eq!(right > 0., matches!(channel, 1 | 2 | 5));
            assert_eq!(mono[0].sample(sample), (left + right) * 0.5);
        }
        for tap in stereo.iter().chain(&mono) {
            assert!((tap.sample(|_| 1.) - 1.).abs() < 1e-6);
        }
    }

    #[test]
    fn stereo_spreads_over_surround_without_reaching_the_subwoofer() {
        let sample = |taps: &[Tap], i: usize| taps[i].sample(|c| [0.8f32, -0.2][c]);
        let taps = output_taps(2, 8);
        assert_eq!(taps.len(), 8);
        for (i, want) in [
            (0, 0.8),
            (1, -0.2),
            (2, 0.3),
            (3, 0.0),
            (4, 0.8 * std::f32::consts::FRAC_1_SQRT_2),
            (5, -0.2 * std::f32::consts::FRAC_1_SQRT_2),
            (6, 0.8 * std::f32::consts::FRAC_1_SQRT_2),
            (7, -0.2 * std::f32::consts::FRAC_1_SQRT_2),
        ] {
            assert!((sample(&taps, i) - want).abs() < 1e-6, "{i}");
        }
        let mono = output_taps(2, 1);
        assert!((mono[0].sample(|c| [0.8f32, -0.2][c]) - 0.3).abs() < 1e-6);
        let stereo = output_taps(1, 2);
        assert_eq!([0, 1].map(|i| stereo[i].sample(|_| 0.5)), [0.5, 0.5]);
    }
}

mod ring_tests {
    use super::*;

    #[test]
    fn sample_ring_wraps_without_losing_order() {
        let mut ring = SampleRing::with_capacity(5);
        ring.push(&[1., 2., 3.]);
        let mut out = [0.; 2];
        assert_eq!(ring.take(&mut out), 2);
        assert_eq!(out, [1., 2.]);
        ring.push(&[4., 5., 6., 7.]);
        let mut rest = [0.; 8];
        assert_eq!(ring.take(&mut rest), 5);
        assert_eq!(&rest[..5], &[3., 4., 5., 6., 7.]);
        assert!(ring.is_empty());
        ring.push(&[8., 9., 10., 11., 12., 13.]);
        assert_eq!(ring.len(), 5);
        assert_eq!(ring.take(&mut rest), 5);
        assert_eq!(&rest[..5], &[8., 9., 10., 11., 12.]);
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn alsa_devices_are_listed_once() {
        let (mic, screen) = ("fifine Microphone, USB Audio", "HDA ATI HDMI, PL2445H");
        let list = [
            (
                "alsa:null",
                "Discard all samples (playback) or generate zero samples (capture)",
            ),
            ("alsa:default", "Default ALSA Output"),
            ("alsa:plughw:CARD=HDMI,DEV=10", screen),
            ("alsa:sysdefault:CARD=Microphone", mic),
            ("alsa:front:CARD=Microphone,DEV=0", mic),
            ("alsa:surround51:CARD=Microphone,DEV=0", mic),
            ("alsa:hdmi:CARD=HDMI,DEV=4", screen),
            ("alsa:hw:CARD=0,DEV=0", mic),
            ("alsa:plughw:CARD=0,DEV=0", mic),
            // Two screens of the same model.
            ("alsa:plughw:CARD=2,DEV=10", screen),
            ("alsa:plughw:CARD=2,DEV=11", screen),
        ];
        let list = list
            .map(|(id, name)| (id.to_owned(), name.to_owned()))
            .to_vec();
        let ids: Vec<_> = one_way_each(list).into_iter().map(|(id, _)| id).collect();
        assert_eq!(
            ids,
            [
                "alsa:sysdefault:CARD=Microphone",
                "alsa:plughw:CARD=2,DEV=10",
                "alsa:plughw:CARD=2,DEV=11"
            ]
        );
    }
}
