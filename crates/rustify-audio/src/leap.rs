//! Reads a song with jumps in it. The sound before a jump goes over into the one after it within some thousandths
//! of a second just in front of the beat, so the beat itself stays whole.
use crate::alike::Leap;
use crate::local::StreamDecoder;
use std::collections::VecDeque;

/// For so long both sounds are heard.
const FADE_MS: f64 = 14.;

pub(crate) struct Leaper {
    reader: StreamDecoder,
    pub(crate) rate: u32,
    pub(crate) channels: usize,
    /// The frame of the song that comes next.
    at: u64,
    /// From which frame it goes on at which other one.
    plan: Vec<[u64; 2]>,
    next: usize,
    /// Frames that were read since it went on somewhere.
    given: u64,
    /// The jumps that are in them: after how many, and by how many frames they went ahead.
    pub(crate) leaps: VecDeque<(u64, i64)>,
    fade: usize,
    old: Vec<f32>,
    new: Vec<f32>,
}
impl Leaper {
    pub(crate) fn new(reader: StreamDecoder) -> Self {
        let (rate, channels) = (reader.rate, reader.channels);
        let fade = (FADE_MS * rate as f64 / 1000.) as usize;
        Self { reader, rate, channels, at: 0, plan: Vec::new(), next: 0, given: 0, leaps: VecDeque::new(), fade, old: Vec::new(), new: Vec::new() }
    }
    /// The jumps from here on. More of them can come later.
    pub(crate) fn set_plan(&mut self, plan: &[Leap]) {
        let frame = |ms: f64| ((ms.max(0.) * self.rate as f64 / 1000.) as u64).saturating_sub(self.fade as u64);
        self.plan = plan.iter().map(|l| [frame(l.from), frame(l.to)]).collect()
    }
    pub(crate) fn seek(&mut self, frame: u64) -> Result<bool, String> {
        (self.at, self.next, self.given) = (frame, 0, 0);
        self.leaps.clear();
        self.reader.seek(frame)
    }
    /// What comes next, without the jumps in it.
    pub(crate) fn samples(&self) -> &[f32] {
        self.reader.samples()
    }
    /// Adds what comes next to `to`. `false` where the song is over.
    pub(crate) fn read(&mut self, to: &mut Vec<f32>) -> Result<bool, String> {
        let have = self.reader.samples().len() / self.channels;
        while let Some(&[from, there]) = self.plan.get(self.next).filter(|l| l[0] < self.at + have as u64) {
            self.next += 1;
            // It begins behind it.
            let Some(before) = from.checked_sub(self.at) else { continue };
            to.extend_from_slice(&self.reader.samples()[..before as usize * self.channels]);
            self.reader.pass(before as usize);
            self.given += before;
            let (mut old, mut new) = (std::mem::take(&mut self.old), std::mem::take(&mut self.new));
            (old.clear(), new.clear());
            self.gather(&mut old)?;
            let mut more = self.reader.seek(there)?;
            if more {
                more = self.gather(&mut new)?
            }
            let frames = new.len() / self.channels;
            old.resize(new.len(), 0.);
            for (i, (x, y)) in old.chunks_exact(self.channels).zip(new.chunks_exact(self.channels)).enumerate() {
                let t = (i as f32 + 0.5) / frames as f32;
                let t = t * t * (3. - 2. * t);
                to.extend(x.iter().zip(y).map(|(x, y)| x + (y - x) * t))
            }
            self.leaps.push_back((self.given, there as i64 - from as i64));
            self.given += frames as u64;
            self.at = there + frames as u64;
            (self.old, self.new) = (old, new);
            return Ok(more);
        }
        to.extend_from_slice(self.reader.samples());
        self.given += have as u64;
        self.at += have as u64;
        self.reader.advance()
    }
    /// Takes as much as a jump needs. `false` where the song is over.
    fn gather(&mut self, to: &mut Vec<f32>) -> Result<bool, String> {
        let all = self.fade * self.channels;
        loop {
            let part = self.reader.samples();
            let count = part.len().min(all - to.len());
            to.extend_from_slice(&part[..count]);
            let rest = part.len() - count;
            self.reader.pass(count / self.channels);
            if rest == 0 && !self.reader.advance()? {
                return Ok(false);
            }
            if to.len() >= all {
                return Ok(true);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A song in which every frame says where it is.
    fn song(frames: usize) -> Leaper {
        let samples = (0..frames).flat_map(|n| [n as i16, -(n as i16)]);
        Leaper::new(crate::playback::clicks::ints(1000, 2, samples))
    }
    fn all(l: &mut Leaper) -> Vec<i32> {
        let mut out = Vec::new();
        while l.read(&mut out).unwrap() {}
        out.chunks(2).inspect(|f| assert!((f[0] + f[1]).abs() < 1e-3)).map(|f| (f[0] * 32_768.).round() as i32).collect()
    }

    #[test]
    fn a_jump_goes_on_at_the_other_place_on_the_frame() {
        let mut l = song(9000);
        l.set_plan(&[Leap { from: 5000., to: 2000. }, Leap { from: 3000., to: 8000. }]);
        let heard = all(&mut l);
        // To 5000, from 2000 to 3000, and from 8000 to the end.
        assert_eq!(heard.len(), 5000 + 1000 + 1000);
        let fade = 14;
        assert!(heard[..5000 - fade].iter().enumerate().all(|(n, x)| n as i32 == *x));
        assert!((0..1000 - fade).all(|n| heard[5000 + n] == 2000 + n as i32), "{:?}", &heard[4980..5010]);
        assert!((0..1000).all(|n| heard[6000 + n] == 8000 + n as i32), "{:?}", &heard[5980..6010]);
        assert_eq!(Vec::from(l.leaps.clone()), [(4986, -3000), (5986, 5000)]);
        // It begins after the first of them, which is left out then.
        l.set_plan(&[Leap { from: 500., to: 100. }, Leap { from: 1500., to: 8500. }]);
        assert!(l.seek(1000).unwrap());
        let heard = all(&mut l);
        assert_eq!((heard.len(), heard[0], heard[500]), (1000, 1000, 8500));
        assert_eq!(l.leaps.len(), 1);
    }
}
