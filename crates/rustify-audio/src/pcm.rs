//! A file as plain sound, two channels of 16 bits, for speakers in the network that cannot read its format.
use crate::StreamDecoder;
use std::path::Path;

pub struct Pcm {
    reader: StreamDecoder,
    rate: u32,
    /// Where between two frames of the file the next one is taken from.
    at: f64,
    /// Frames of the file that are not used up yet.
    left: Vec<[f32; 2]>,
    over: bool,
}
impl Pcm {
    /// At `rate`, or at that of the file.
    pub fn open(path: &Path, rate: Option<u32>) -> Result<Self, String> {
        let reader = StreamDecoder::file(path)?;
        let rate = rate.unwrap_or(reader.rate);
        let mut pcm = Self { reader, rate, at: 0., left: Vec::new(), over: false };
        pcm.take();
        Ok(pcm)
    }
    pub fn rate(&self) -> u32 {
        self.rate
    }
    /// 0 when the file does not say.
    pub fn duration_ms(&self) -> u64 {
        self.reader.duration_ms
    }
    fn take(&mut self) {
        let two = self.reader.channels > 1;
        self.left.extend(self.reader.samples().chunks_exact(self.reader.channels).map(|f| [f[0], f[two as usize]]))
    }
    /// Goes on from this frame of what it gives.
    pub fn seek(&mut self, frame: u64) {
        let from = frame as f64 * self.reader.rate as f64 / self.rate as f64;
        self.left.clear();
        self.at = from.fract();
        self.over = !matches!(self.reader.seek(from as u64), Ok(true));
        if !self.over {
            self.take()
        }
    }
    /// Fills `out` with left and right in turn, and tells how many frames there were.
    pub fn read(&mut self, out: &mut [i16]) -> usize {
        let step = self.reader.rate as f64 / self.rate as f64;
        let mut done = 0;
        for to in out.chunks_exact_mut(2) {
            while self.at as usize + 1 >= self.left.len() && !self.over {
                match self.reader.advance() {
                    Ok(true) => self.take(),
                    _ => self.over = true,
                }
            }
            let i = self.at as usize;
            let Some(&now) = self.left.get(i) else { break };
            let next = self.left.get(i + 1).copied().unwrap_or(now);
            let share = self.at.fract() as f32;
            for c in 0..2 {
                to[c] = ((now[c] + (next[c] - now[c]) * share) * 32767.).round().clamp(-32768., 32767.) as i16
            }
            self.at += step;
            done += 1;
            // Not after every frame: the rest moves to the front.
            if self.at >= 8192. {
                self.drop_used()
            }
        }
        self.drop_used();
        done
    }
    fn drop_used(&mut self) {
        let used = (self.at as usize).min(self.left.len());
        self.left.drain(..used);
        self.at -= used as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, rate: u32, channels: u16, frames: u32) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("rustify-pcm-{}-{name}.wav", std::process::id()));
        let bytes = frames * channels as u32 * 2;
        let mut wav = [b"RIFF".as_slice(), &(36 + bytes).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &1u16.to_le_bytes(), &channels.to_le_bytes()].concat();
        wav.extend([rate, rate * channels as u32 * 2].map(u32::to_le_bytes).concat());
        wav.extend([channels * 2, 16].map(u16::to_le_bytes).concat());
        wav.extend([b"data".as_slice(), &bytes.to_le_bytes()].concat());
        for i in 0..frames {
            for c in 0..channels {
                wav.extend((i as i16 * if c == 0 { 1 } else { -1 }).to_le_bytes())
            }
        }
        std::fs::write(&path, wav).unwrap();
        path
    }

    #[test]
    fn a_file_comes_out_as_it_is_from_any_place() {
        let path = file("same", 44_100, 2, 20_000);
        let mut pcm = Pcm::open(&path, None).unwrap();
        assert_eq!((pcm.rate(), pcm.duration_ms()), (44_100, 453));
        let mut out = vec![0; 30_000 * 2];
        assert_eq!(pcm.read(&mut out), 20_000);
        assert!((0..20_000).all(|i| (out[i * 2] - i as i16).abs() <= 1 && (out[i * 2 + 1] + i as i16).abs() <= 1));
        assert_eq!(pcm.read(&mut out), 0);
        pcm.seek(12_345);
        assert_eq!(pcm.read(&mut out[..200]), 100);
        assert!((out[0] - 12_345).abs() <= 1, "{}", out[0]);
        pcm.seek(50_000);
        assert_eq!(pcm.read(&mut out), 0);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn another_rate_and_one_channel_fit_too() {
        let path = file("mono", 22_050, 1, 10_000);
        let mut pcm = Pcm::open(&path, Some(44_100)).unwrap();
        let mut out = vec![0; 30_000 * 2];
        let frames = pcm.read(&mut out);
        assert!((19_998..=20_000).contains(&frames), "{frames}");
        assert!((0..19_900).all(|i| (out[i * 2] - (i / 2) as i16).abs() <= 1 && out[i * 2] == out[i * 2 + 1]));
        pcm.seek(9_000);
        pcm.read(&mut out[..2]);
        assert!((out[0] - 4_500).abs() <= 1);
        let _ = std::fs::remove_file(path);
    }
}
