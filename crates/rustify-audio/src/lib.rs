//! Ogg Vorbis decoding and audio playback for the Rust Spotify engine.

mod alike;
mod aside;
mod away;
mod bands;
pub mod chain;
mod compare;
mod correct;
pub mod eq;
mod exclusive;
pub mod flac;
pub mod growing;
mod leap;
pub mod local;
mod loudness;
mod mix;
pub mod ogg;
pub mod others;
mod outline;
pub mod outputs;
mod pcm;
mod pitch;
pub mod playback;
#[cfg(target_os = "linux")]
mod pulse;
mod quiet;
mod room;
mod scope;
#[cfg(windows)]
mod sessions;
mod space;
mod spectrum;
mod speech;
mod speed;
#[cfg(target_os = "linux")]
mod streams;
mod voice;
pub mod text;
#[cfg(windows)]
mod wasapi;
pub use alike::{Leap, Places, LONGEST_MS};
pub use away::{is_away, AWAY, CLOCK};
pub use bands::{Bands, BANDS};
pub use compare::Listen;
pub use correct::{Correction, Filter, Shape, Unusable};
pub use outputs::{system_volume, Sink};
pub use quiet::silences;
pub use scope::{Scope, Tones, TONES};
pub use space::Crossfeed;
pub use speed::Way;
pub use spectrum::Spectrum;

pub use chain::{Live, Source};
pub use eq::{EqShared, EQ_BANDS, EQ_FREQUENCIES, EQ_MAX_DB};
pub use exclusive::{exclusive_id, Exclusive, Refusal, EXCLUSIVE};
pub use flac::decode_flac;
pub use growing::GrowingAudio;
pub use local::{decode_file, decode_file_bytes, probe_info, AudioInfo, StreamDecoder, MAX_SHIFT, SONG_PACE};
pub use loudness::{measure, tagged};
pub use mix::{Blend, Curve, CurvePoint, EqBlend, FilterBlend, VolumeBlend};
pub use ogg::{decode_ogg_vorbis, vorbis_info, DecodedAudio};
pub use others::{Others, Program};
pub use outline::outline;
pub use pcm::Pcm;
pub use playback::Player;

/// Detects Ogg/FLAC by magic and decodes into interleaved f32 PCM.
pub fn decode_audio(data: &[u8]) -> Result<DecodedAudio, String> {
    let flac_magic = data.starts_with(b"fLaC")
        || data
            .windows(4)
            .take(64)
            .any(|w| w == b"fLaC");
    if flac_magic {
        decode_flac(data)
    } else {
        decode_ogg_vorbis(data)
    }
}
