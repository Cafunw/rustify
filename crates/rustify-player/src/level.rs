//! Plays all songs equally loud, as Spotify does. Spotify says how loud a song is when its files are asked for, and
//! files on this computer may have it in their tags. Any other song is measured, and its gain glides to the right
//! place. While an album plays in its order, its quiet songs stay quieter than its loud ones.
use super::*;
use rustify_core::local_files;

/// Longer files are podcasts and mixes, which take too long to measure.
const LONGEST_MS: u64 = 20 * 60 * 1000;
/// The songs of an album on this computer that are measured together.
const ALBUM: usize = 60;

/// What a song is multiplied by when nobody has said or measured how loud it is.
fn guess(uri: &str, wanted: VolumeLevel) -> f32 {
    let speech = uri.starts_with("spotify:episode:");
    (if speech { Loudness::SPEECH } else { Loudness::TYPICAL }).gain(wanted)
}

impl QueueModel {
    /// The songs of the album that the song `uri` is played from, if they come in their order.
    pub(crate) fn album_in_order(&self, uri: &str) -> Option<&[Track]> {
        let all = &self.context_tracks;
        if self.shuffle {
            return None;
        }
        let at = all.iter().position(|t| t.uri == uri)?;
        if self.context_uri.starts_with("spotify:album:") {
            return Some(all);
        }
        // Files are one long list, sorted by their albums.
        if !local_files::is_local_uri(uri) {
            return None;
        }
        let name = |t: &Track| t.album.as_ref().map(|a| a.name.clone()).filter(|n| !n.is_empty());
        let album = name(&all[at])?;
        let same = |t: &&Track| name(t).as_ref() == Some(&album);
        let before = all[..at].iter().rev().take_while(same).count();
        let after = all[at..].iter().take_while(same).count();
        (before + after > 1).then(|| &all[at - before..at + after])
    }
}

fn measured(audio: Result<StreamDecoder, String>) -> Option<Loudness> {
    let (level, peak) = rustify_audio::measure(audio.ok()?)?;
    Loudness::new(level, peak)
}

/// Finds out how loud files are that nothing is known about, the first one first. All of them together are an album.
fn measure_files(uris: Vec<String>, levels: &Levels) {
    let mut songs = Vec::new();
    for uri in &uris {
        let Some(file) = local_files::entry_for_uri(uri) else { continue };
        if levels.get(uri).is_none() {
            let [song, album] = rustify_audio::tagged(&file.path).map(|l| l.and_then(|(level, peak)| Loudness::new(level, peak)));
            if let Some(song) = song.or_else(|| measured(StreamDecoder::file(&file.path))).or(album) {
                levels.note(uri, SongLoudness { song, album })
            }
        }
        if let Some(SongLoudness { song, album: None }) = levels.get(uri) {
            songs.push((song, file.duration_ms.max(1)))
        }
    }
    if uris.len() > 1 && songs.len() == uris.len() {
        let album = Loudness::of_album(&songs);
        for (uri, (song, _)) in uris.iter().zip(songs) {
            levels.note(uri, SongLoudness { song, album })
        }
    }
}

impl Engine {
    /// What to multiply a song by.
    pub(super) fn gain(&self, uri: &str) -> f32 {
        let Some(wanted) = self.normalize else { return 1. };
        let Some(known) = self.known_level(uri) else { return guess(uri, wanted) };
        // Within an album, a quiet song is meant to be quiet.
        let whole = known.album.filter(|_| self.queue.album_in_order(uri).is_some());
        whole.unwrap_or(known.song).gain(wanted)
    }

    fn known_level(&self, uri: &str) -> Option<SongLoudness> {
        self.levels.get(uri).or_else(|| self.levels.get(&known_relink(uri)?))
    }

    /// The gain of what plays, in dB.
    pub(super) fn shown_level(&self) -> Option<f32> {
        let now = self.state.now_playing.as_ref().filter(|t| self.normalize.is_some() && t.narration.is_none())?;
        Some(20. * self.gain(&now.uri).log10())
    }

    /// A preview comes as a file of its own.
    pub(super) fn clip_gain(&self) -> f32 {
        self.normalize.map_or(1., |wanted| Loudness::TYPICAL.gain(wanted))
    }

    /// The voice of the DJ is made for songs at the normal level.
    pub(super) fn voice_gain(&self) -> f32 {
        self.normalize.map_or(1., |wanted| 10f32.powf((wanted.level() - VolumeLevel::Normal.level()) / 20.))
    }

    pub(super) fn set_normalize(&mut self, level: Option<VolumeLevel>) {
        if std::mem::replace(&mut self.normalize, level) != level {
            if let Some(uri) = self.state.now_playing.as_ref().map(|t| t.uri.clone()) {
                self.measure(&uri)
            }
            self.apply_gain();
            self.publish()
        }
    }

    pub(super) fn apply_gain(&mut self) {
        self.levels_seen = (self.levels.serial(), self.queue.shuffle);
        let (Some(player), Some(now)) = (&self.player, &self.state.now_playing) else { return };
        let next = self.coming.as_ref().map_or(1., |c| self.gain(&c.track.uri));
        player.set_gain(self.gain(&now.uri), next);
        self.state.level = self.shown_level()
    }

    /// Looks whether something new is known. `arrived` tells that the song that plays is there as a whole.
    pub(super) fn follow_levels(&mut self, arrived: bool) {
        if self.normalize.is_none() {
            return;
        }
        if self.levels_seen != (self.levels.serial(), self.queue.shuffle) {
            self.apply_gain();
            self.publish()
        }
        if arrived && self.measured_whole != Some(self.state.playback_generation) {
            self.measured_whole = Some(self.state.playback_generation);
            if let Some(uri) = self.state.now_playing.as_ref().map(|t| t.uri.clone()) {
                self.measure(&uri)
            }
        }
    }

    /// Finds out how loud a song is that nothing is known about, next to playback. Songs that come from Spotify now
    /// bring theirs along.
    pub(super) fn measure(&mut self, uri: &str) {
        if self.normalize.is_none() || !Transpose::moves(uri) || self.measured.contains(uri) {
            return;
        }
        let (known, local) = (self.known_level(uri), local_files::is_local_uri(uri));
        let album = self.queue.album_in_order(uri).filter(|_| local && known.is_none_or(|k| k.album.is_none()));
        if known.is_some() && album.is_none() {
            return;
        }
        let (levels, turn) = (self.levels.clone(), self.measuring.clone());
        if local {
            if local_files::entry_for_uri(uri).is_none_or(|f| f.duration_ms > LONGEST_MS) {
                return;
            }
            let others = album.unwrap_or_default().iter().take(ALBUM).map(|t| t.uri.clone()).filter(|u| u != uri);
            let uris: Vec<String> = std::iter::once(uri.to_owned()).chain(others).collect();
            self.measured.extend(uris.iter().cloned());
            std::thread::spawn(move || {
                let _turn = turn.lock();
                measure_files(uris, &levels)
            });
            return;
        }
        let Some((_, file)) = self.cache.open(uri).or_else(|| self.cache.open(&known_relink(uri)?)) else { return };
        self.measured.insert(uri.to_owned());
        let (sp, uri) = (self.loader.sp.clone(), uri.to_owned());
        self.loader.spawn(async move {
            // Spotify also knows how loud the album is.
            if let Ok((_, Some(known))) = sp.audio_files_for_track(&uri).await {
                return levels.note(&uri, known);
            }
            std::thread::spawn(move || {
                let _turn = turn.lock();
                if let Some(song) = measured(StreamDecoder::cached(file)) {
                    levels.note(&uri, SongLoudness { song, album: None })
                }
            });
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustify_core::catalog::AlbumRef;

    fn engine(name: &str) -> (Engine, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("rustify-level-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = AudioCache::new(&dir, 1 << 20);
        let loader = Loader::new(ApiClient::new("test"), cache.clone()).unwrap();
        (Engine::new(Default::default(), mpsc::channel().1, loader, cache, Arc::new(EqShared::new())), dir)
    }

    #[test]
    fn songs_get_equally_loud_and_an_album_stays_as_it_was_made() {
        let (mut engine, dir) = engine("gain");
        let db = |engine: &Engine, uri| (20. * engine.gain(uri).log10() * 100.).round() / 100.;
        let loud = |level| Loudness { level, peak: 0. };
        engine.levels.note("loud", SongLoudness { song: loud(-6.), album: Some(loud(-9.)) });
        engine.levels.note("soft", SongLoudness { song: loud(-13.), album: Some(loud(-9.)) });
        assert_eq!((db(&engine, "loud"), db(&engine, "soft")), (-8., -1.));
        // Nobody knows it yet, so it is played like most songs.
        assert_eq!((db(&engine, "new"), db(&engine, "spotify:episode:new")), (-6., 0.));
        let album = ["loud", "soft"].map(|uri| Track { uri: uri.into(), ..Default::default() }).to_vec();
        engine.queue.set_context("A".into(), "spotify:album:a".into(), album, 0);
        assert_eq!((db(&engine, "loud"), db(&engine, "soft")), (-5., -5.));
        engine.queue.set_shuffle(true);
        assert_eq!((db(&engine, "loud"), db(&engine, "soft")), (-8., -1.));
        engine.normalize = Some(VolumeLevel::Quiet);
        assert_eq!(db(&engine, "loud"), -13.);
        engine.normalize = None;
        assert_eq!((engine.gain("loud"), engine.gain("new"), engine.voice_gain(), engine.clip_gain()), (1., 1., 1., 1.));
        let _ = std::fs::remove_dir_all(dir);
    }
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
        assert_eq!(q.album_in_order(&album[1].uri).map(<[_]>::len), Some(3));
        q.set_shuffle(true);
        assert!(q.album_in_order(&album[1].uri).is_none());
        q.set_shuffle(false);
        assert!(q.album_in_order(&songs("track", &["A"; 9])[8].uri).is_none(), "a song of the queue");
        q.set_context("Mine".into(), "spotify:playlist:p".into(), album.clone(), 0);
        assert!(q.album_in_order(&album[1].uri).is_none());
        let files = songs("local", &["", "A", "B", "B", "B", "C", ""]);
        q.set_context("Files".into(), "rustify:files".into(), files.clone(), 0);
        let run = |n: usize| q.album_in_order(&files[n].uri).map(|r| r.iter().map(|t| t.uri.rsplit(':').next().unwrap().to_owned()).collect::<String>());
        assert_eq!([0, 1, 2, 3, 4, 5, 6].map(run), [None, None, Some("234".into()), Some("234".into()), Some("234".into()), None, None]);
    }
}
