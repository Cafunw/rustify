//! Songs at the same loudness. Spotify says how loud a song is when its files are asked for, and local files may have
//! it in their tags. Any other song is measured once it is there as a whole, and its gain glides to the right place.
//! While an album plays in its order, its quiet songs stay quieter than its loud ones.
use super::*;
use rustify_audio::{loudness, Loudness};
use rustify_core::local_files;
use rustify_core::loudness::{Known, Store};

/// Most songs are about as loud as this, so one that is not measured yet is played as if it was.
const USUAL: Loudness = Loudness { lufs: -9., peak: 0. };
/// Longer ones are podcasts and mixes, which take too long to measure.
const LONGEST_MS: u64 = 20 * 60 * 1000;
/// The songs of a local album that are measured together.
const ALBUM: usize = 60;

pub(crate) struct Levels {
    pub(crate) on: bool,
    pub(crate) store: Arc<Store>,
    /// What the gain was set for: the version of the store, and whether songs are shuffled.
    seen: (u64, bool),
    asked: HashSet<String>,
    /// One song is measured at a time.
    turn: Arc<Mutex<()>>,
}
impl Levels {
    pub(crate) fn new(store: Arc<Store>) -> Self {
        Self { on: false, store, seen: (0, false), asked: HashSet::new(), turn: Default::default() }
    }
}

impl QueueModel {
    /// The songs of the album `track` is played from, if they come in their order.
    pub(crate) fn album_in_order(&self, track: &Track) -> Option<&[Track]> {
        let all = &self.context_tracks;
        if self.shuffle {
            return None;
        }
        let at = all.iter().position(|t| t.uri == track.uri)?;
        if self.context_uri.starts_with("spotify:album:") {
            return Some(all);
        }
        // Files are one long list, sorted by their albums.
        if !local_files::is_local_uri(&track.uri) {
            return None;
        }
        let name = |t: &Track| t.album.as_ref().map(|a| a.name.clone()).filter(|n| !n.is_empty());
        let album = name(track)?;
        let same = |t: &&Track| name(t).as_ref() == Some(&album);
        let before = all[..at].iter().rev().take_while(same).count();
        let after = all[at..].iter().take_while(same).count();
        (before + after > 1).then(|| &all[at - before..at + after])
    }
}

/// Measures files that nothing is known about yet, the first one first. All of them together are an album.
fn measure_files(uris: Vec<String>, store: &Store) {
    let mut album = Vec::new();
    for uri in &uris {
        let Some(file) = local_files::entry_for_uri(uri) else { continue };
        if store.get(uri).and_then(|k| k.song).is_none() {
            let [song, album] = loudness::tagged(&file.path);
            let song = song.or_else(|| loudness::measure(StreamDecoder::file(&file.path).ok()?, || true));
            store.add(uri, Known { song, album });
        }
        if let Some(Known { song: Some(song), album: None }) = store.get(uri) {
            album.push((song, file.duration_ms.max(1)))
        }
    }
    if uris.len() > 1 && album.len() == uris.len() {
        let album = Loudness::of_album(&album);
        for uri in &uris {
            store.add(uri, Known { song: None, album })
        }
    }
}

impl Engine {
    pub(crate) fn even_out(&mut self, on: bool) {
        if std::mem::replace(&mut self.levels.on, on) != on {
            self.apply_levels();
            self.publish()
        }
    }

    /// What the samples of a song are multiplied by, and whether that is known and not only likely.
    pub(crate) fn level(&self, track: &Track) -> (f32, bool) {
        if !self.levels.on || track.narration.is_some() {
            return (1., true);
        }
        let known = self.levels.store.get(&track.uri).unwrap_or_default();
        let album = self.queue.album_in_order(track).and(known.album);
        let loudness = album.or(known.song).or(known.album);
        (10f32.powf(loudness.unwrap_or(USUAL).gain_db() / 20.), loudness.is_some())
    }

    pub(crate) fn apply_levels(&mut self) {
        self.levels.seen = (self.levels.store.version(), self.queue.shuffle);
        let (Some(player), Some(now)) = (&self.player, &self.state.now_playing) else { return };
        let next = self.coming.as_ref().map_or(1., |c| self.level(&c.track).0);
        player.set_levels(self.level(now).0, next);
        self.state.level = self.shown_level()
    }
    /// The gain of what plays, in dB.
    pub(crate) fn shown_level(&self) -> Option<f32> {
        let now = self.state.now_playing.as_ref().filter(|t| self.levels.on && t.narration.is_none())?;
        Some(20. * self.level(now).0.log10())
    }

    /// Looks whether something new is known, and asks about the song that plays. `arrived` tells that it is there
    /// as a whole.
    pub(crate) fn follow_levels(&mut self, arrived: bool) {
        if !self.levels.on {
            return;
        }
        if self.levels.seen != (self.levels.store.version(), self.queue.shuffle) {
            self.apply_levels();
            self.publish()
        }
        if arrived && self.state.now_playing.as_ref().is_some_and(|t| !self.levels.asked.contains(&t.uri)) {
            if let Some(track) = self.state.now_playing.clone() {
                self.ask_level(&track)
            }
        }
    }

    /// Finds out how loud a song is that nothing is known about. The answer is there a little later.
    pub(crate) fn ask_level(&mut self, track: &Track) {
        if !self.levels.on || !Transpose::moves(&track.uri) || track.narration.is_some() || track.duration_ms > LONGEST_MS {
            return;
        }
        let known = self.levels.store.get(&track.uri).unwrap_or_default();
        let local = local_files::is_local_uri(&track.uri);
        let album = self.queue.album_in_order(track).filter(|_| local && known.album.is_none());
        if known.song.is_some() && album.is_none() || !self.levels.asked.insert(track.uri.clone()) {
            return;
        }
        let (store, turn, uri) = (self.levels.store.clone(), self.levels.turn.clone(), track.uri.clone());
        if local {
            let others = album.unwrap_or_default().iter().take(ALBUM).map(|t| t.uri.clone()).filter(|u| *u != uri);
            let uris: Vec<String> = std::iter::once(uri.clone()).chain(others).collect();
            self.levels.asked.extend(uris.iter().cloned());
            std::thread::spawn(move || {
                let _turn = turn.lock();
                measure_files(uris, &store)
            });
            return;
        }
        // One that is not there yet brings the answer along.
        if self.cache.open(&uri).is_none() {
            self.levels.asked.remove(&uri);
            return;
        }
        let (sp, cache) = (self.loader.sp.clone(), self.cache.clone());
        self.loader.spawn(async move {
            let _ = sp.audio_files_for_track(&uri).await;
            if store.get(&uri).and_then(|k| k.song).is_none() {
                std::thread::spawn(move || {
                    let _turn = turn.lock();
                    let song = cache.open(&uri).and_then(|(_, file)| loudness::measure(StreamDecoder::cached(file).ok()?, || true));
                    store.add(&uri, Known { song, album: None })
                });
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustify_core::catalog::AlbumRef;

    fn songs(kind: &str, albums: &[&str]) -> Vec<Track> {
        let track = |(n, album): (usize, &&str)| Track {
            uri: format!("spotify:{kind}:{n}"),
            album: Some(AlbumRef { uri: String::new(), name: album.to_string() }),
            duration_ms: 200_000,
            ..Default::default()
        };
        albums.iter().enumerate().map(track).collect()
    }
    #[test]
    fn an_album_keeps_its_own_differences_only_in_its_order() {
        let mut q = QueueModel::new();
        let album = songs("track", &["A", "A", "A"]);
        q.set_context("A".into(), "spotify:album:a".into(), album.clone(), 0);
        assert_eq!(q.album_in_order(&album[1]).map(<[_]>::len), Some(3));
        q.set_shuffle(true);
        assert!(q.album_in_order(&album[1]).is_none());
        q.set_shuffle(false);
        assert!(q.album_in_order(&songs("track", &["A"; 9])[8]).is_none(), "a song of the queue");
        q.set_context("Mine".into(), "spotify:playlist:p".into(), album.clone(), 0);
        assert!(q.album_in_order(&album[1]).is_none());
        let files = songs("local", &["", "A", "B", "B", "B", "C", ""]);
        q.set_context("Files".into(), "rustify:files".into(), files.clone(), 0);
        let run = |n: usize| q.album_in_order(&files[n]).map(|r| r.iter().map(|t| t.uri.rsplit(':').next().unwrap().to_owned()).collect::<String>());
        assert_eq!([0, 1, 2, 3, 4, 5, 6].map(run), [None, None, Some("234".into()), Some("234".into()), Some("234".into()), None, None]);
    }
}
