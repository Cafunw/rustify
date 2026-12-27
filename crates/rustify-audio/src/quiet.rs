//! Where a song is silent.
use crate::StreamDecoder;

/// Nothing in a silent part is louder than this, which is 60 dB below the loudest there can be.
const FLOOR: f32 = 0.001;
/// Looked at together, in ms.
const STEP: u64 = 20;
/// The shortest part that is told, in ms.
const LEAST: u64 = 300;

/// The silent parts of a song in their order, each from where to where in ms. All of it is looked through, so this takes
/// a moment.
pub fn silences(mut song: StreamDecoder) -> Vec<(u32, u32)> {
    let mut find = Find::new(song.rate, song.channels);
    loop {
        find.add(song.samples());
        match song.advance() {
            Ok(true) => (),
            Ok(false) => return find.finish(),
            // Nobody knows what is in the rest of it.
            Err(_) => return Vec::new(),
        }
    }
}

struct Find {
    channels: usize,
    rate: u64,
    /// Frames that are looked at together, how many of them there are already, and the loudest sample in them.
    step: u64,
    some: u64,
    peak: f32,
    done: u64,
    /// Where the silence that lasts began.
    since: Option<u64>,
    all: Vec<(u32, u32)>,
}
impl Find {
    fn new(rate: u32, channels: usize) -> Self {
        let rate = rate.max(1) as u64;
        Self { channels: channels.max(1), rate, step: (rate * STEP / 1000).max(1), some: 0, peak: 0., done: 0, since: None, all: Vec::new() }
    }
    fn add(&mut self, samples: &[f32]) {
        for frame in samples.chunks_exact(self.channels) {
            self.peak = frame.iter().fold(self.peak, |m, x| m.max(x.abs()));
            self.some += 1;
            if self.some == self.step {
                self.look()
            }
        }
    }
    fn look(&mut self) {
        if self.peak > FLOOR {
            self.end()
        } else {
            self.since.get_or_insert(self.done);
        }
        self.done += self.some;
        (self.some, self.peak) = (0, 0.)
    }
    fn end(&mut self) {
        let ms = |frame: u64| (frame * 1000 / self.rate) as u32;
        if let Some(from) = self.since.take().filter(|from| (self.done - from) * 1000 >= LEAST * self.rate) {
            self.all.push((ms(from), ms(self.done)))
        }
    }
    fn finish(mut self) -> Vec<(u32, u32)> {
        if self.some > 0 {
            self.look()
        }
        self.end();
        self.all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_is_found_wherever_it_is() {
        let find = |rate: u32, channels: usize, song: &dyn Fn(f32) -> f32, secs: f32| {
            let mut f = Find::new(rate, channels);
            let all: Vec<f32> = (0..(rate as f32 * secs) as usize).flat_map(|n| std::iter::repeat_n(song(n as f32 / rate as f32), channels)).collect();
            all.chunks(1000 * channels).for_each(|c| f.add(c));
            f.finish()
        };
        let tone = |t: f32| (t * 2000.).sin();
        assert_eq!(find(44_100, 2, &|t| tone(t) * 0.1, 2.), []);
        // A quiet start, a hidden song, and a hiss that nobody hears at the end.
        let song = |t: f32| if t < 0.5 { 0. } else if t < 2. { tone(t) * 0.01 } else if t < 6. { 0. } else if t < 7. { tone(t) } else { tone(t) * 0.0005 };
        for (rate, channels) in [(44_100, 2), (8_000, 1)] {
            let all = find(rate, channels, &song, 8.);
            assert_eq!(all.len(), 3, "{all:?}");
            for (found, there) in all.iter().zip([(0u32, 500u32), (2_000, 6_000), (7_000, 8_000)]) {
                assert!(found.0.abs_diff(there.0) <= 20 && found.1.abs_diff(there.1) <= 20, "{all:?}")
            }
        }
        // As short as this it is a breath.
        assert_eq!(find(44_100, 1, &|t| if (1. ..1.2).contains(&t) { 0. } else { tone(t) }, 2.), []);
    }
}
