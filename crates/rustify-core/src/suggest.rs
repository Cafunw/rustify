//! Songs that fit a playlist, as Spotify's own clients show them below the listener's playlists.
use crate::catalog::{load_autoplay, load_playlist_for, AlbumRef, ArtistRef, ImageSet, ImageSource, Track};
use crate::{ApiClient, SpClient, SpotifyError};
use serde_json::{json, Value};
use std::collections::HashSet;

/// What can still be skipped in one request. Older ones are left out here.
const SKIPS: usize = 300;

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}
/// The address of something that is only named by its id there.
fn address(kind: &str, id: &str) -> String {
    if id.is_empty() || id.starts_with("spotify:") { id.to_owned() } else { format!("spotify:{kind}:{id}") }
}
/// The songs of an answer. Nobody documents it, so what is not as expected is left out.
fn parse(v: &Value) -> Vec<Track> {
    let song = |t: &Value| {
        let original = text(t, "originalId");
        let uri = if original.starts_with("spotify:track:") { original.to_owned() } else { address("track", text(t, "id")) };
        let title = text(t, "name");
        if !uri.starts_with("spotify:track:") || title.is_empty() {
            return None;
        }
        let artists: Vec<ArtistRef> = t["artists"].as_array().into_iter().flatten().map(|a| ArtistRef { uri: address("artist", text(a, "id")), name: text(a, "name").into() }).filter(|a| !a.name.is_empty()).collect();
        let album = &t["album"];
        let picture = |key: &str, side: u32| Some(text(album, key)).filter(|u| u.starts_with("https://")).map(|url| ImageSource { url: url.into(), width: Some(side), height: Some(side) });
        Some(Track {
            uri,
            title: title.into(),
            artist_names: artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", "),
            artists,
            album: Some(AlbumRef { uri: address("album", text(album, "id")), name: text(album, "name").into() }).filter(|a| !a.name.is_empty()),
            duration_ms: t["duration"].as_u64().unwrap_or(0),
            art: ImageSet { sources: [picture("imageUrl", 300), picture("largeImageUrl", 640)].into_iter().flatten().collect() },
            playable: true,
            explicit: t["explicit"].as_bool().unwrap_or(false),
            ..Default::default()
        })
    };
    v["recommendedTracks"].as_array().into_iter().flatten().filter_map(song).collect()
}
impl SpClient {
    /// Up to `many` songs that fit the playlist, without those in `skip`.
    async fn extend(&self, playlist: &str, skip: &[String], many: usize) -> Result<Vec<Track>, SpotifyError> {
        let ids: Vec<&str> = skip.iter().rev().take(SKIPS).filter_map(|u| u.strip_prefix("spotify:track:")).collect();
        let body = |ids: &[&str]| json!({ "playlistURI": playlist, "trackSkipIDs": ids, "numResults": many });
        let url = "https://spclient.wg.spotify.com/playlistextender/extendp/";
        match self.api().post_json(url, &body(&ids)).await {
            Ok(v) => Ok(parse(&v)),
            // In what form it wants those ids is a guess. Without them more songs help as well.
            Err(_) if !ids.is_empty() => Ok(parse(&self.api().post_json(url, &json!({ "playlistURI": playlist, "trackSkipIDs": [], "numResults": 100 })).await?)),
            Err(e) => Err(e),
        }
    }
}
/// Songs that fit the playlist and are not in `skip`, best first. `last` is a song of it, from which Spotify would go on
/// playing: that, and the radio of the playlist, help out when its own answer has too few.
pub async fn songs_for(sp: &SpClient, api: &ApiClient, playlist: &str, last: Option<&str>, skip: &[String], many: usize) -> Vec<Track> {
    let mut seen: HashSet<String> = skip.iter().cloned().collect();
    let mut out: Vec<Track> = Vec::new();
    let mut take = |songs: Vec<Track>, out: &mut Vec<Track>| out.extend(songs.into_iter().filter(|t| t.playable && t.uri.starts_with("spotify:track:") && seen.insert(t.uri.clone())));
    take(sp.extend(playlist, skip, many).await.unwrap_or_default(), &mut out);
    let Some(last) = last.filter(|_| out.len() < many / 2) else { return out };
    take(load_autoplay(sp, api, playlist, last).await.unwrap_or_default(), &mut out);
    if out.len() < many / 2 {
        if let Ok(radio) = sp.radio_playlist(playlist).await {
            take(load_playlist_for(sp, api, &radio, None).await.map(|l| l.tracks).unwrap_or_default(), &mut out)
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_becomes_songs() {
        let v = json!({
            "recommendedTracks": [
                { "id": "6U9V", "originalId": "spotify:track:6U9V", "name": "Low Sun", "artists": [{ "id": "2qan", "name": "Vera Lund" }, { "id": "", "name": "Oda" }],
                  "album": { "id": "2yDF", "name": "Water", "imageUrl": "https://i.scdn.co/image/a", "largeImageUrl": "https://i.scdn.co/image/b" },
                  "duration": 184927, "explicit": true, "popularity": 91, "score": 98.0, "contentRating": [] },
                { "id": "7abc", "name": "Only the least" },
                { "id": "8abc" },
                { "originalId": "spotify:episode:9", "name": "No song" },
                "nonsense"
            ],
            "request": {}, "details": {}
        });
        let all = parse(&v);
        assert_eq!(all.iter().map(|t| t.uri.as_str()).collect::<Vec<_>>(), ["spotify:track:6U9V", "spotify:track:7abc"]);
        let t = &all[0];
        assert_eq!((t.artist_names.as_str(), t.duration_ms, t.explicit, t.playable), ("Vera Lund, Oda", 184_927, true, true));
        assert_eq!(t.album.as_ref().map(|a| a.uri.as_str()), Some("spotify:album:2yDF"));
        assert_eq!(t.art.sources.len(), 2);
        assert!(all[1].album.is_none() && all[1].art.sources.is_empty());
        for broken in [json!(null), json!([]), json!({ "recommendedTracks": 5 }), json!({ "error": "no" })] {
            assert!(parse(&broken).is_empty())
        }
    }
}
