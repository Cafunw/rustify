//! Which songs are related to a song: what it samples, who samples it, whose song it is, and who else plays it.
//! MusicBrainz, a free encyclopedia, knows that. It gets the number that the recording has all over the world, and
//! nothing about the listener.

use crate::{ApiClient, SpotifyError};
use serde_json::Value;
use std::collections::HashMap;
use std::time::{Duration, Instant};

const HOST: &str = "https://musicbrainz.org/ws/2";
const AGENT: &str = concat!("Rustify/", env!("CARGO_PKG_VERSION"), " (https://github.com/Davidonchik/rustify)");
/// It asks for no more than one request in a second.
const PAUSE: Duration = Duration::from_millis(1100);
const PATIENCE: Duration = Duration::from_secs(25);
/// How often it is asked again when it has too much to do.
const TRIES: u32 = 4;
/// Songs of each kind that are told of.
const MOST: usize = 40;
/// Works whose first recording is looked for.
const WORKS: usize = 4;

/// What a song is to the one that was asked about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Tie {
    /// Parts of it are heard in the song.
    Samples,
    /// The song is a new version of this one, or a remix.
    Original,
    /// The song was made from it: another text, another language, a melody that was taken over.
    BasedOn,
    SampledBy,
    Covers,
    Remixes,
    /// Songs that were made from it.
    Later,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Relative {
    pub tie: Tie,
    pub title: String,
    /// Empty where it is not known who plays it.
    pub artist: String,
    pub year: Option<u16>,
    /// How many recordings there are of it.
    pub times: usize,
}
/// Something written that may have many recordings.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Work {
    id: String,
    title: String,
    /// What it is to the song. Nothing for the work that the song itself is a recording of, and whether as a cover.
    tie: Result<Tie, bool>,
}

fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().trim().to_owned()
}
fn relations<'a>(v: &'a Value, of: &str) -> impl Iterator<Item = &'a Value> {
    let of = of.to_owned();
    v["relations"].as_array().into_iter().flatten().filter(move |r| r["target-type"] == of.as_str())
}
fn has(r: &Value, attribute: &str) -> bool {
    r["attributes"].as_array().into_iter().flatten().any(|a| a == attribute)
}
fn year(v: &Value) -> Option<u16> {
    v.as_str()?.get(..4)?.parse().ok().filter(|y| *y > 1000)
}
/// Everybody who plays a recording as one line, and the first of them.
fn players(v: &Value) -> (String, String) {
    let all = v["artist-credit"].as_array().map(Vec::as_slice).unwrap_or_default();
    // Names in brackets stand for nobody, like "[unknown]".
    if all.iter().any(|a| text(a, "name").starts_with('[')) {
        return Default::default();
    }
    (all.iter().map(|a| text(a, "name") + a["joinphrase"].as_str().unwrap_or_default()).collect(), all.first().map(|a| text(a, "name")).unwrap_or_default())
}
/// Names and titles that only differ in how they are written.
fn key(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}
fn relative(tie: Tie, r: &Value) -> Option<Relative> {
    let song = &r["recording"];
    let title = text(song, "title");
    (!title.is_empty()).then(|| Relative { tie, title, artist: players(song).0, year: year(&r["begin"]).or_else(|| year(&song["first-release-date"])), times: 1 })
}
/// What a recording says of itself: its relatives, and what it is a recording of.
fn recording(v: &Value) -> (Vec<Relative>, Vec<Work>) {
    let mut songs: Vec<&Value> = relations(v, "recording").collect();
    // A famous song is in more mixes with other songs than it has remixes, and they tell less.
    songs.sort_by_key(|r| r["type"] == "mashes up");
    let songs = songs.into_iter().filter_map(|r| {
        let forward = r["direction"] == "forward";
        let tie = match (r["type"].as_str()?, forward) {
            ("samples material" | "mashes up", true) => Tie::Samples,
            ("samples material", false) => Tie::SampledBy,
            ("remix", true) => Tie::Original,
            ("remix" | "mashes up", false) => Tie::Remixes,
            _ => return None,
        };
        relative(tie, r)
    });
    let mut works = Vec::new();
    for r in relations(v, "work").filter(|r| r["type"] == "performance" && !has(r, "medley")) {
        works.push(Work { id: text(&r["work"], "id"), title: text(&r["work"], "title"), tie: Err(has(r, "cover")) });
        for r in relations(&r["work"], "work") {
            let tie = match (r["type"].as_str(), r["direction"] == "forward") {
                (Some("based on"), false) => Tie::BasedOn,
                (Some("based on"), true) | (Some("other version"), _) => Tie::Later,
                _ => continue,
            };
            works.push(Work { id: text(&r["work"], "id"), title: text(&r["work"], "title"), tie: Ok(tie) })
        }
    }
    works.retain(|w| !w.id.is_empty());
    (songs.collect(), works)
}
/// The recordings of something written, of which `own` made the one that was asked about, as a cover or not.
fn performed(v: &Value, own: &str, cover: bool) -> Vec<Relative> {
    let mut out = Vec::new();
    let mut first: Vec<(bool, Relative)> = Vec::new();
    for r in relations(v, "recording").filter(|r| r["type"] == "performance" && !has(r, "medley") && !has(r, "partial")) {
        let by = key(&players(&r["recording"]).1);
        if by.is_empty() || by == key(own) {
            continue;
        }
        if has(r, "cover") {
            out.extend(relative(Tie::Covers, r))
        } else if cover {
            first.extend(relative(Tie::Original, r).map(|s| (has(r, "live"), s)))
        }
    }
    // Everybody whose version is not a cover may have been the first. One of them has to be enough.
    first.sort_by_key(|(live, s)| (*live, s.year.unwrap_or(u16::MAX)));
    out.extend(first.into_iter().map(|s| s.1).next());
    out
}
/// The one who made something written known: whoever has the most recordings of it that are no covers.
fn made_known(v: &Value) -> Option<(String, String, Option<u16>)> {
    let mut all: HashMap<String, (usize, String, String, Option<u16>)> = HashMap::new();
    for r in relations(v, "recording").filter(|r| r["type"] == "performance" && !has(r, "cover") && !has(r, "medley")) {
        let Some(s) = relative(Tie::Later, r).filter(|s| !s.artist.is_empty()) else { continue };
        let e = all.entry(key(&s.artist)).or_insert_with(|| (0, s.title.clone(), s.artist.clone(), s.year));
        e.0 += if has(r, "live") { 1 } else { 3 };
        e.3 = e.3.into_iter().chain(s.year).min()
    }
    all.into_values().max_by(|a, b| a.0.cmp(&b.0).then_with(|| b.2.cmp(&a.2))).map(|e| (e.1, e.2, e.3))
}
/// Every song once, those with the most recordings first.
fn tidy(mut all: Vec<Relative>) -> Vec<Relative> {
    // A song that is sampled is often listed as what the new one was made from as well.
    let sampled: Vec<(String, String)> = all.iter().filter(|s| matches!(s.tie, Tie::Samples | Tie::SampledBy)).map(|s| (key(&s.title), key(&s.artist))).collect();
    all.retain(|s| !matches!(s.tie, Tie::BasedOn | Tie::Later) || !sampled.contains(&(key(&s.title), key(&s.artist))));
    let mut places: HashMap<(Tie, String, String), usize> = HashMap::new();
    let mut out: Vec<Relative> = Vec::new();
    for s in all {
        match places.entry((s.tie, key(&s.title), key(&s.artist))) {
            std::collections::hash_map::Entry::Occupied(at) => {
                let there = &mut out[*at.get()];
                there.times += s.times;
                there.year = there.year.into_iter().chain(s.year).min()
            }
            std::collections::hash_map::Entry::Vacant(at) => {
                at.insert(out.len());
                out.push(s)
            }
        }
    }
    out.sort_by(|a, b| a.tie.cmp(&b.tie).then(b.times.cmp(&a.times)).then(a.year.unwrap_or(u16::MAX).cmp(&b.year.unwrap_or(u16::MAX))));
    let mut counts: HashMap<Tie, usize> = HashMap::new();
    out.retain(|s| {
        let n = counts.entry(s.tie).or_default();
        *n += 1;
        *n <= MOST
    });
    out
}

/// When it was asked last, by anybody here.
static LAST: tokio::sync::Mutex<Option<Instant>> = tokio::sync::Mutex::const_new(None);

/// Asks for one of its pages. Nothing if it has no such page.
async fn get(api: &ApiClient, path: &str) -> Result<Option<Value>, SpotifyError> {
    let busy = || SpotifyError::Status { status: 503, body: String::new() };
    for n in 1..=TRIES {
        {
            let mut last = LAST.lock().await;
            if let Some(left) = last.and_then(|l| PAUSE.checked_sub(l.elapsed())) {
                tokio::time::sleep(left).await
            }
            *last = Some(Instant::now())
        }
        match tokio::time::timeout(PATIENCE, api.get_public_bytes(&format!("{HOST}/{path}"), &[("User-Agent", AGENT)])).await {
            Err(_) => return Err(busy()),
            Ok(Ok(page)) => return Ok(Some(serde_json::from_slice(&page)?)),
            Ok(Err(SpotifyError::Status { status: 400 | 404, .. })) => return Ok(None),
            Ok(Err(SpotifyError::Status { status: 429 | 503, .. })) if n < TRIES => tokio::time::sleep(PAUSE * 2 * n).await,
            Ok(Err(e)) => return Err(e),
        }
    }
    Err(busy())
}
/// Looks for the relatives of the recording with this number. `tell` gets all that are known each time there are more,
/// as it takes a few seconds. Returns where a person can read on, or nothing if the recording is not known there.
pub async fn origins(api: &ApiClient, isrc: &str, mut tell: impl FnMut(Vec<Relative>)) -> Result<Option<String>, SpotifyError> {
    if isrc.len() != 12 || !isrc.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Ok(None);
    }
    let Some(known) = get(api, &format!("isrc/{isrc}?fmt=json")).await? else { return Ok(None) };
    let ids: Vec<String> = known["recordings"].as_array().into_iter().flatten().map(|r| text(r, "id")).filter(|id| !id.is_empty()).collect();
    let Some(first) = ids.first().cloned() else { return Ok(None) };
    let (mut all, mut works, mut own) = (Vec::new(), Vec::<Work>::new(), String::new());
    // One number can stand for a recording that is listed twice, of which one says more.
    for id in ids.iter().take(2) {
        let Some(page) = get(api, &format!("recording/{id}?fmt=json&inc=artist-credits+recording-rels+work-rels+work-level-rels")).await? else { continue };
        let (songs, found) = recording(&page);
        own = players(&page).1;
        all.extend(songs);
        for w in found {
            if !works.iter().any(|x| x.id == w.id) {
                works.push(w)
            }
        }
        tell(tidy(all.clone()))
    }
    // The work of the song itself first, then those that it comes from.
    works.sort_by_key(|w| w.tie.map_or(None, Some));
    for w in works.into_iter().take(WORKS) {
        // What was found so far is worth more than an error.
        let Ok(Some(page)) = get(api, &format!("work/{}?fmt=json&inc=recording-rels+artist-credits", w.id)).await else { continue };
        match w.tie {
            Err(cover) => all.extend(performed(&page, &own, cover)),
            Ok(tie) => {
                let (title, artist, year) = made_known(&page).unwrap_or_else(|| (w.title.clone(), String::new(), None));
                all.push(Relative { tie, title, artist, year, times: 1 })
            }
        }
        tell(tidy(all.clone()))
    }
    Ok(Some(format!("https://musicbrainz.org/recording/{first}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn played(title: &str, by: &str, attributes: &[&str], begin: Option<&str>) -> Value {
        let who = json!([{"name": by, "joinphrase": ""}]);
        json!({"type": "performance", "direction": "backward", "target-type": "recording", "attributes": attributes, "begin": begin, "recording": {"title": title, "artist-credit": who}})
    }
    fn names(all: &[Relative]) -> Vec<(Tie, &str, &str, usize)> {
        all.iter().map(|s| (s.tie, s.title.as_str(), s.artist.as_str(), s.times)).collect()
    }

    #[test]
    fn a_recording_tells_of_its_samples_and_its_work() {
        let song = |kind: &str, to: &str, title: &str| json!({"type": kind, "direction": to, "target-type": "recording", "attributes": [], "begin": null, "recording": {"title": title, "artist-credit": [{"name": "Vera Lund", "joinphrase": " feat. "}, {"name": "Juno Vale"}]}});
        let older = json!({"type": "based on", "direction": "backward", "target-type": "work", "work": {"id": "w2", "title": "Old Tide"}});
        let page = json!({"relations": [
            song("mashes up", "backward", "Undertow vs. Gravel"),
            song("samples material", "forward", "Porch Light"),
            song("samples material", "backward", "Night Bus"),
            song("remix", "backward", "Undertow (Dub)"),
            song("DJ-mix", "backward", "A Long Night"),
            {"type": "performance", "direction": "forward", "target-type": "work", "attributes": ["cover", "live"], "work": {"id": "w1", "title": "Undertow", "relations": [older]}},
            {"type": "producer", "direction": "backward", "target-type": "artist", "artist": {"name": "Somebody"}},
        ]});
        let (songs, works) = recording(&page);
        let by = "Vera Lund feat. Juno Vale";
        assert_eq!(names(&songs), [(Tie::Samples, "Porch Light", by, 1), (Tie::SampledBy, "Night Bus", by, 1), (Tie::Remixes, "Undertow (Dub)", by, 1), (Tie::Remixes, "Undertow vs. Gravel", by, 1)]);
        // What is sampled is not told of a second time.
        let twice = |tie| Relative { tie, title: "Porch light".into(), artist: by.into(), year: None, times: 1 };
        assert_eq!(names(&tidy(vec![twice(Tie::BasedOn), twice(Tie::Samples)])), [(Tie::Samples, "Porch light", by, 1)]);
        assert_eq!(works, [Work { id: "w1".into(), title: "Undertow".into(), tie: Err(true) }, Work { id: "w2".into(), title: "Old Tide".into(), tie: Ok(Tie::BasedOn) }]);
        assert_eq!(recording(&json!({"error": "x"})), (vec![], vec![]));
    }
    #[test]
    fn covers_and_the_first_version_come_from_the_work() {
        let page = json!({"relations": [
            played("Undertow", "Vera Lund", &["live"], Some("1985-03-01")),
            played("Undertow", "Vera Lund", &[], Some("1984")),
            played("Undertow", "Teo Marsh", &["cover"], Some("1999")),
            played("Undertow", "Night Ferry", &["cover", "live"], None),
            played("UNDERTOW", "Night Ferry", &["cover"], Some("2004-11")),
            played("Undertow / Gravel", "Juno Vale", &["cover", "medley"], None),
            played("Undertow", "Mikro Sonata", &["cover"], None),
        ]});
        let mut own = tidy(performed(&page, "Vera Lund", false));
        assert_eq!(names(&own), [(Tie::Covers, "Undertow", "Night Ferry", 2), (Tie::Covers, "Undertow", "Teo Marsh", 1), (Tie::Covers, "Undertow", "Mikro Sonata", 1)]);
        assert_eq!(own[0].year, Some(2004));
        own = tidy(performed(&page, "Mikro Sonata", true));
        assert_eq!(names(&own)[0], (Tie::Original, "Undertow", "Vera Lund", 1));
        assert_eq!((own[0].year, own.len()), (Some(1984), 3), "a cover has a first version, and others next to it");
        assert_eq!(made_known(&page), Some(("Undertow".into(), "Vera Lund".into(), Some(1984))));
        assert_eq!(made_known(&json!({})), None);
        assert_eq!(players(&played("Undertow", "[unknown]", &[], None)["recording"]).0, "");
    }
}
