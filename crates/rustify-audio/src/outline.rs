//! How loud a song is from its beginning to its end, for a picture of it.
use crate::StreamDecoder;

/// So many values are there for a second.
const PER_SECOND: usize = 20;

/// Decodes a song to its end, and returns how loud it is in each twentieth of a second, from 0 to about 1. Takes about
/// a second, and stops early when `wanted` says so.
pub fn outline(mut song: StreamDecoder, wanted: impl Fn() -> bool) -> Option<Vec<f32>> {
    let (channels, step) = (song.channels.max(1), (song.rate as usize / PER_SECOND).max(1));
    let (mut out, mut power, mut filled) = (Vec::new(), 0f64, 0);
    loop {
        for frame in song.samples().chunks_exact(channels) {
            power += frame.iter().map(|x| (x * x) as f64).sum::<f64>() / channels as f64;
            filled += 1;
            if filled == step {
                out.push((power / step as f64).sqrt() as f32);
                (power, filled) = (0., 0)
            }
        }
        match song.advance() {
            Ok(true) if wanted() => (),
            Ok(false) => return Some(out),
            // Half of a song would be drawn as all of it.
            _ => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn a_song_has_its_outline() {
        // Two seconds, of which the second one is louder.
        let rate = 8_000u32;
        let mut wav = [b"RIFF".as_slice(), &(rate * 4 + 36).to_le_bytes(), b"WAVEfmt \x10\0\0\0\x01\0\x01\0"].concat();
        wav.extend([rate, rate * 2].map(u32::to_le_bytes).concat());
        wav.extend_from_slice(b"\x02\0\x10\0data");
        wav.extend((rate * 4).to_le_bytes());
        wav.extend((0..rate * 2).flat_map(|n| {
            let level = if n < rate { 3_000. } else { 24_000. };
            (((n as f32 * 0.4).sin() * level) as i16).to_le_bytes()
        }));
        let wav = Arc::new(wav);
        let song = || StreamDecoder::bytes(wav.clone(), "wav").unwrap();
        let all = outline(song(), || true).unwrap();
        assert_eq!(all.len(), 2 * PER_SECOND);
        assert!(all[..PER_SECOND].iter().all(|v| (0.05..0.08).contains(v)), "{all:?}");
        assert!(all[PER_SECOND..].iter().all(|v| (0.45..0.6).contains(v)), "{all:?}");
        assert!(outline(song(), || false).is_none(), "nobody wants it any more");
    }
}
