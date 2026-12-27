//! What a song is and what it goes through on its way to the speaker, told by the parts that do it.
use crate::eq::EqEffect;
use crate::space::Crossfeed;
use std::sync::atomic::{AtomicU32, Ordering};
use symphonia::core::codecs::{self, CodecParameters, CodecType};

/// What is in the file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Source {
    pub codec: &'static str,
    /// Nothing was thrown away to make the file smaller.
    pub lossless: bool,
    /// Of a sample, if the file has samples. 0 otherwise.
    pub bits: u32,
    pub rate: u32,
    pub channels: u32,
}
impl Source {
    pub(crate) fn new(params: &CodecParameters, rate: u32, channels: usize) -> Self {
        let (codec, lossless) = name(params.codec);
        let bits = if lossless { params.bits_per_sample.or(params.bits_per_coded_sample).unwrap_or(0) } else { 0 };
        Self { codec, lossless, bits, rate, channels: channels as u32 }
    }
}
fn name(codec: CodecType) -> (&'static str, bool) {
    match codec {
        codecs::CODEC_TYPE_FLAC => ("FLAC", true),
        codecs::CODEC_TYPE_ALAC => ("ALAC", true),
        codecs::CODEC_TYPE_VORBIS => ("Ogg Vorbis", false),
        codecs::CODEC_TYPE_MP3 => ("MP3", false),
        codecs::CODEC_TYPE_MP2 => ("MP2", false),
        codecs::CODEC_TYPE_MP1 => ("MP1", false),
        codecs::CODEC_TYPE_AAC => ("AAC", false),
        // Eight bits on a curve, from telephones.
        codecs::CODEC_TYPE_PCM_ALAW | codecs::CODEC_TYPE_PCM_MULAW => ("PCM", false),
        _ => ("PCM", true),
    }
}

/// What is done to the sound right now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Live {
    /// What the song is multiplied by to be as loud as the others.
    pub level: f32,
    /// In semitones.
    pub shift: f32,
    /// How much of the voice is taken away, up to 1.
    pub voice: f32,
    /// How much of the song goes by in a second.
    pub speed: f32,
    /// Bands of the equalizer that change something, and what comes after them, in dB.
    pub bands: u32,
    pub preamp: f32,
    pub effect: EqEffect,
    /// From 0, here, to 1, down the hall.
    pub distance: f32,
    pub crossfeed: Crossfeed,
    /// What is left of each side.
    pub sides: [f32; 2],
    /// Filters for the headphones.
    pub filters: u32,
    pub volume: f32,
    /// How far the limiter turns the loudest moment down, in dB.
    pub limiter: f32,
}
impl Default for Live {
    fn default() -> Self {
        Self {
            level: 1.,
            shift: 0.,
            voice: 0.,
            speed: 1.,
            bands: 0,
            preamp: 0.,
            effect: EqEffect::None,
            distance: 0.,
            crossfeed: Crossfeed::Off,
            sides: [1.; 2],
            filters: 0,
            volume: 1.,
            limiter: 0.,
        }
    }
}

/// The audio thread writes it once for a buffer, and anybody may read it.
#[derive(Debug)]
pub(crate) struct Report([AtomicU32; 14]);
impl Default for Report {
    fn default() -> Self {
        let out = Self(Default::default());
        out.write(&Live::default());
        out
    }
}
impl Report {
    pub(crate) fn write(&self, l: &Live) {
        let floats = [l.level, l.shift, l.speed, l.preamp, l.sides[0], l.sides[1], l.volume, l.limiter, l.distance].map(f32::to_bits);
        let numbers = [l.bands, l.effect.index() as u32, l.crossfeed as u32, l.filters, l.voice.to_bits()];
        for (to, v) in self.0.iter().zip(floats.into_iter().chain(numbers)) {
            to.store(v, Ordering::Relaxed)
        }
    }
    pub(crate) fn read(&self) -> Live {
        let v: [u32; 14] = std::array::from_fn(|i| self.0[i].load(Ordering::Relaxed));
        let f = |i: usize| f32::from_bits(v[i]);
        Live {
            level: f(0),
            shift: f(1),
            speed: f(2),
            preamp: f(3),
            sides: [f(4), f(5)],
            volume: f(6),
            limiter: f(7),
            distance: f(8),
            bands: v[9],
            effect: EqEffect::from_index(v[10] as usize),
            crossfeed: Crossfeed::from_index(v[11] as usize),
            filters: v[12],
            voice: f(13),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eq::{EqConfig, EqRuntime, EqShared};
    use std::sync::Arc;

    #[test]
    fn the_report_says_what_the_running_chain_does() {
        let eq = Arc::new(EqShared::new());
        assert_eq!(eq.live(), Live::default());
        let mut chain = EqRuntime::new(eq.clone(), 48_000., 2);
        let play = |chain: &mut EqRuntime, level: f32| {
            for _ in 0..40 {
                chain.begin_buffer();
                for n in 0..480 {
                    let x = (n as f32 * 0.13).sin() * level;
                    chain.frame(&mut [x, x], 1.);
                }
            }
            chain.begin_buffer();
        };
        play(&mut chain, 0.5);
        assert_eq!(eq.live(), Live::default(), "nothing is done");
        let mut cfg = EqConfig { enabled: true, preamp: Some(-2.), effect: EqEffect::Echo, ..Default::default() };
        (cfg.gains[2], cfg.gains[7]) = (6., -3.);
        eq.configure(cfg);
        eq.set_crossfeed(Crossfeed::Light);
        eq.set_balance(-0.5);
        play(&mut chain, 0.1);
        let live = eq.live();
        assert_eq!((live.bands, live.effect, live.crossfeed, live.sides), (2, EqEffect::Echo, Crossfeed::Light, [1., 0.5]));
        assert!((live.preamp + 2.).abs() < 0.001 && live.limiter == 0., "{live:?}");
        play(&mut chain, 2.5);
        assert!(eq.live().limiter < -3., "{:?}", eq.live());
        cfg.enabled = false;
        eq.configure(cfg);
        eq.set_crossfeed(Crossfeed::Off);
        eq.set_balance(0.);
        play(&mut chain, 0.1);
        play(&mut chain, 0.1);
        assert_eq!(eq.live(), Live::default(), "and nothing again");
    }
}
