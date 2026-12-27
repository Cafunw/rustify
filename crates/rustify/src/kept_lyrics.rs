//! Lyrics that lie beside the songs that were downloaded, so they are there without the internet too, and
//! at once.
use super::*;
use std::future::Future;

/// Kept lyrics are shown without asking again for this long. Words are corrected and timed better later on.
const NEW_FOR: Duration = Duration::from_secs(14 * 24 * 60 * 60);
/// Who has them already does not wait longer than this for better ones, and neither does a download.
const PATIENCE: Duration = Duration::from_millis(if cfg!(test) { 60 } else { 6000 });

/// The lyrics of a song from its download, or else what `ask` brings. That goes to the download.
async fn kept_or(cache: &AudioCache, uri: &str, ask: impl Future<Output = Result<lyrics::Lyrics, SpotifyError>>) -> Result<lyrics::Lyrics, SpotifyError> {
    let new = match cache.pinned_lyrics(uri) {
        Some((kept, age)) if age < NEW_FOR => return Ok(kept),
        // When LRCLIB does not answer, Spotify may know less than what is here.
        Some((kept, _)) => match tokio::time::timeout(PATIENCE, ask).await {
            Ok(Ok(new)) if lyrics::precision(&new) >= lyrics::precision(&kept) => new,
            _ => return Ok(kept),
        },
        None => ask.await?,
    };
    let _ = cache.put_pinned_lyrics(uri, &new);
    Ok(new)
}

/// Runs `song`, which downloads the audio of a song, and brings its lyrics along. A song without any, or
/// whose lyrics do not come, is downloaded all the same.
pub async fn along(cache: &AudioCache, uri: &str, song: impl Future<Output = Result<(), SpotifyError>>, ask: impl Future<Output = Result<lyrics::Lyrics, SpotifyError>>) -> Result<(), SpotifyError> {
    if !uri.starts_with("spotify:track:") || cache.pinned_lyrics(uri).is_some() {
        return song.await;
    }
    tokio::pin!(song, ask);
    let words = tokio::select! {
        done = &mut song => {
            done?;
            tokio::time::timeout(PATIENCE, ask).await.ok()
        }
        words = &mut ask => {
            song.await?;
            Some(words)
        }
    };
    if let Some(Ok(words)) = words {
        let _ = cache.put_pinned_lyrics(uri, &words);
    }
    Ok(())
}

impl Jobs {
    pub async fn lyrics(&self, uri: &str) -> Result<lyrics::Lyrics, SpotifyError> {
        kept_or(&AudioCache::default_dir(), uri, lyrics::load_lyrics(&self.api, uri)).await
    }
}
impl Desk {
    /// Gets the lyrics of a song that was downloaded without them, once it plays.
    pub fn complete_download(&self, uri: &str) {
        if !uri.starts_with("spotify:track:") || !self.downloads.has_track(uri) || cfg!(test) {
            return;
        }
        let (j, uri) = (self.jobs.clone(), uri.to_owned());
        tokio::spawn(async move {
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                return;
            }
            let _ = tokio::time::timeout(Duration::from_secs(40), j.lyrics(&uri)).await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SONG: &str = "spotify:track:a";

    fn cache(name: &str) -> AudioCache {
        let dir = std::env::temp_dir().join(format!("rustify-kept-lyrics-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        AudioCache::new(dir, 1024)
    }
    fn words(text: &str, sync: &str) -> lyrics::Lyrics {
        lyrics::Lyrics { sync_type: sync.into(), lines: vec![lyrics::LyricLine { words: text.into(), ..Default::default() }], ..Default::default() }
    }
    async fn offline() -> Result<lyrics::Lyrics, SpotifyError> {
        Err(SpotifyError::Io(std::io::Error::other("offline")))
    }
    fn first(l: Result<lyrics::Lyrics, SpotifyError>) -> Option<String> {
        l.ok().map(|l| l.lines[0].words.clone())
    }
    fn make_old(cache: &AudioCache) {
        let file = std::fs::File::options().append(true).open(cache.pinned_dir().join("a.lyrics")).unwrap();
        file.set_modified(std::time::SystemTime::now() - NEW_FOR - Duration::from_secs(60)).unwrap()
    }

    #[tokio::test]
    async fn a_downloaded_song_has_its_lyrics_without_the_internet() {
        let cache = cache("offline");
        let song = async { cache.put_pinned(SONG, 1, &[1; 128]) };
        along(&cache, SONG, song, async { Ok(words("One", "LINE_SYNCED")) }).await.unwrap();
        assert_eq!(first(kept_or(&cache, SONG, offline()).await).as_deref(), Some("One"));
        assert!(kept_or(&cache, "spotify:track:b", offline()).await.is_err());
        // Not asked again while they are new, and then only for something that is no worse.
        assert_eq!(first(kept_or(&cache, SONG, async { panic!("asked") }).await).as_deref(), Some("One"));
        make_old(&cache);
        assert_eq!(first(kept_or(&cache, SONG, offline()).await).as_deref(), Some("One"));
        assert_eq!(first(kept_or(&cache, SONG, async { Ok(words("Plain", "UNSYNCED")) }).await).as_deref(), Some("One"));
        assert_eq!(first(kept_or(&cache, SONG, async { Ok(words("Two", "LINE_SYNCED")) }).await).as_deref(), Some("Two"));
        assert_eq!(first(kept_or(&cache, SONG, async { panic!("asked") }).await).as_deref(), Some("Two"));
        let _ = std::fs::remove_dir_all(cache.dir());
    }

    #[tokio::test]
    async fn a_download_does_not_wait_or_fail_for_lyrics() {
        let cache = cache("along");
        let song = async { cache.put_pinned(SONG, 1, &[1; 128]) };
        along(&cache, SONG, song, offline()).await.unwrap();
        along(&cache, SONG, async { Ok(()) }, std::future::pending()).await.unwrap();
        assert!(cache.pinned_lyrics(SONG).is_none());
        // They may come first. Of a song that failed nothing stays.
        let late = async {
            tokio::time::sleep(PATIENCE * 2).await;
            Err(SpotifyError::MissingToken)
        };
        assert!(along(&cache, "spotify:track:b", late, async { Ok(words("One", "UNSYNCED")) }).await.is_err());
        assert!(cache.pinned_lyrics("spotify:track:b").is_none());
        // A song that is here from an earlier version gets them once they are asked for.
        assert_eq!(first(kept_or(&cache, SONG, async { Ok(words("One", "UNSYNCED")) }).await).as_deref(), Some("One"));
        assert!(cache.pinned_lyrics(SONG).is_some());
        let _ = std::fs::remove_dir_all(cache.dir());
    }
}
