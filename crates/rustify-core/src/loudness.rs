//! How loud songs are, so that all of them can be played at the same loudness. Spotify tells it together with the
//! audio files. What it does not tell is measured once. Both are kept next to the audio.
use crate::proto::{first_bytes, parse_fields};
use rustify_audio::Loudness;
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

/// So many songs are remembered, the ones that were added last.
const MOST: usize = 5_000;

/// That of a song, and of the album it is on.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Known {
    pub song: Option<Loudness>,
    pub album: Option<Loudness>,
}
impl Known {
    fn line(&self, uri: &str) -> String {
        let pair = |l: Option<Loudness>| l.map_or("- -".into(), |l| format!("{:.2} {:.2}", l.lufs, l.peak));
        format!("{uri} {} {}\n", pair(self.song), pair(self.album))
    }
    fn parse(line: &str) -> Option<(&str, Self)> {
        let mut words = line.split(' ');
        let uri = words.next().filter(|w| !w.is_empty())?;
        let mut pair = || Some((words.next()?.parse::<f32>().ok(), words.next()?.parse::<f32>().ok()));
        let of = |(lufs, peak): (Option<f32>, Option<f32>)| Loudness::new(lufs?, peak?);
        let (song, album) = (of(pair()?), of(pair()?));
        Some((uri, Self { song, album }))
    }
}

/// The songs whose loudness is known. The file is read when somebody asks for the first time.
#[derive(Debug)]
pub struct Store {
    file: PathBuf,
    songs: OnceLock<Mutex<HashMap<String, Known>>>,
    version: AtomicU64,
}
impl Store {
    /// `folder` is where the audio is kept.
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self { file: folder.into().join("loudness.txt"), songs: OnceLock::new(), version: AtomicU64::new(0) }
    }
    fn songs(&self) -> MutexGuard<'_, HashMap<String, Known>> {
        let read = || {
            let text = std::fs::read_to_string(&self.file).unwrap_or_default();
            let lines: Vec<&str> = text.lines().collect();
            let kept = &lines[lines.len().saturating_sub(MOST)..];
            // Songs that were added again are in it more than once, and it only ever gets longer.
            if lines.len() > MOST * 3 / 2 {
                let _ = std::fs::write(&self.file, kept.join("\n") + "\n");
            }
            Mutex::new(kept.iter().filter_map(|l| Known::parse(l)).map(|(uri, k)| (uri.to_owned(), k)).collect())
        };
        self.songs.get_or_init(read).lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn get(&self, uri: &str) -> Option<Known> {
        self.songs().get(uri).copied()
    }
    /// Changes with every song that was added.
    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Acquire)
    }
    /// Adds what is known now. What is missing in it stays as it was.
    pub fn add(&self, uri: &str, new: Known) {
        if uri.is_empty() || uri.contains(char::is_whitespace) {
            return;
        }
        let mut songs = self.songs();
        let old = songs.get(uri).copied().unwrap_or_default();
        let now = Known { song: new.song.or(old.song), album: new.album.or(old.album) };
        if now == old {
            return;
        }
        songs.insert(uri.to_owned(), now);
        // While it is locked, so that lines of two threads do not get mixed up.
        let _ = self.file.parent().map(std::fs::create_dir_all);
        if let Ok(mut file) = std::fs::File::options().create(true).append(true).open(&self.file) {
            let _ = file.write_all(now.line(uri).as_bytes());
        }
        drop(songs);
        self.version.fetch_add(1, Ordering::Release);
    }
}

/// What an answer with the audio files of a song says about its loudness: two numbers each for the song and for its
/// album, in LUFS and in dB. Nobody promises them, so anything unusual counts as nothing.
pub(crate) fn told(files: &[u8]) -> Known {
    let Ok(fields) = parse_fields(files) else { return Known::default() };
    let pair = |num: u32| {
        let inner = parse_fields(first_bytes(&fields, num)?).ok()?;
        let float = |num: u32| {
            let f = inner.iter().find(|f| f.num == num && f.wire == 5)?;
            Some(f32::from_le_bytes(f.bytes.try_into().ok()?))
        };
        // A number that is zero is left out on the way. For a peak that is usual, for a song impossible.
        Loudness::new(float(1).filter(|l| *l < 0.)?, float(2).unwrap_or(0.))
    };
    Known { song: pair(2), album: pair(3) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::field_bytes;

    fn pair(lufs: Option<f32>, peak: Option<f32>) -> Vec<u8> {
        let mut out = Vec::new();
        for (num, v) in [(1u8, lufs), (2, peak)] {
            if let Some(v) = v {
                out.push(num << 3 | 5);
                out.extend(v.to_le_bytes())
            }
        }
        out
    }
    #[test]
    fn the_answer_with_the_files_tells_the_loudness() {
        let answer = |song: &[u8], album: &[u8]| {
            let mut out = Vec::new();
            field_bytes(&mut out, 1, &[]);
            field_bytes(&mut out, 2, song);
            field_bytes(&mut out, 3, album);
            field_bytes(&mut out, 4, b"id");
            told(&out)
        };
        let known = answer(&pair(Some(-7.5), Some(0.4)), &pair(Some(-8.), None));
        assert_eq!(known, Known { song: Loudness::new(-7.5, 0.4), album: Loudness::new(-8., 0.) });
        assert_eq!(answer(&pair(None, Some(-1.)), &pair(Some(f32::NAN), None)), Known::default());
        assert_eq!(answer(&[8, 200], b"nonsense"), Known::default());
        assert_eq!([told(&[]), told(&[0xff; 9])], [Known::default(); 2]);
    }
    #[test]
    fn songs_are_remembered() {
        let dir = std::env::temp_dir().join(format!("rustify-loudness-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let [a, b] = ["spotify:track:a", "spotify:local:x+y"];
        let (quiet, loud) = (Loudness::new(-20.25, -3.), Loudness::new(-6., 1.5));
        let store = Store::new(&dir);
        assert_eq!((store.get(a), store.version()), (None, 0));
        store.add(a, Known { song: quiet, album: None });
        store.add(b, Known { song: loud, album: loud });
        store.add(a, Known { song: None, album: loud });
        assert_eq!(store.version(), 3);
        store.add(a, Known { song: quiet, album: None });
        store.add("two words", Known { song: loud, album: None });
        assert_eq!(store.version(), 3, "nothing new");
        let again = Store::new(&dir);
        assert_eq!(again.get(a), Some(Known { song: quiet, album: loud }));
        assert_eq!(again.get(b), Some(Known { song: loud, album: loud }));
        std::fs::write(dir.join("loudness.txt"), "x\n\nspotify:track:c 1 2 3\nspotify:track:d -9 0 - -\n").unwrap();
        let broken = Store::new(&dir);
        assert_eq!(broken.get("spotify:track:c"), None);
        assert_eq!(broken.get("spotify:track:d").and_then(|k| k.song).map(|l| l.lufs), Some(-9.));
        let long: String = (0..MOST * 2).map(|n| Known { song: loud, album: None }.line(&format!("u{n}"))).collect();
        std::fs::write(dir.join("loudness.txt"), long).unwrap();
        let long = Store::new(&dir);
        assert_eq!((long.get("u0"), long.get(&format!("u{}", MOST * 2 - 1)).is_some()), (None, true));
        assert_eq!(std::fs::read_to_string(dir.join("loudness.txt")).unwrap().lines().count(), MOST);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
