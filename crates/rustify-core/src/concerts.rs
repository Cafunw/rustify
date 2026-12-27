//! Concerts: when the artists play, and what is on near a town that the listener chose.
//!
//! Nobody documents these answers. What does not fit is left out, and an answer without anything that is known here
//! is an error, never an empty list of concerts.
use crate::catalog::{image_set_from_sources, ArtistRef, ImageSet};
use crate::pathfinder::{ensure_no_errors, Pathfinder};
use crate::sharing::{unknown, words};
use crate::SpotifyError;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Debug, Default)]
pub struct Concert {
    pub uri: String,
    pub title: String,
    /// "2027-02-14T19:30" where it takes place, or without the time.
    pub at: String,
    pub city: String,
    pub venue: String,
    pub artists: Vec<ArtistRef>,
    pub art: ImageSet,
    pub canceled: bool,
}
impl Concert {
    /// "2027-02-14"
    pub fn day(&self) -> &str {
        &self.at[..10]
    }
    /// "19:30"
    pub fn time(&self) -> &str {
        self.at.get(11..).unwrap_or("")
    }
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Offer {
    pub seller: String,
    pub link: String,
    /// Where nothing is sold any more.
    pub gone: bool,
    /// The cheapest ticket, "45 EUR".
    pub price: String,
}
#[derive(Clone, Debug, Default)]
pub struct ConcertPage {
    pub concert: Concert,
    /// "18:30"
    pub doors: String,
    /// "18+"
    pub age: String,
    pub region: String,
    pub artists: Vec<(ArtistRef, ImageSet)>,
    pub offers: Vec<Offer>,
    pub related: Vec<Concert>,
}
/// Where an artist plays.
#[derive(Clone, Debug, Default)]
pub struct Tour {
    pub artist: ArtistRef,
    pub near: Vec<Concert>,
    pub all: Vec<Concert>,
}
#[derive(Clone, Debug, Default)]
pub struct Events {
    /// Those that Spotify picked for the listener.
    pub picked: Vec<Concert>,
    pub all: Vec<Concert>,
    /// Where the rest of them begins.
    pub next: Option<String>,
}
/// A town, as Spotify knows it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Town {
    pub id: String,
    pub place: String,
    pub name: String,
    /// With the region and the country.
    pub whole: String,
}

/// The time of an answer as far as it is a date. The numbers are those of the place of the concert, whatever
/// time zone is behind them.
fn moment(v: &Value, keys: &[&str]) -> Option<String> {
    let raw = keys.iter().filter_map(|k| v.pointer(k)?.as_str()).find(|s| s.len() >= 10)?;
    let fits = |s: &str, shape: &str| s.len() == shape.len() && s.bytes().zip(shape.bytes()).all(|(c, want)| if want == b'0' { c.is_ascii_digit() } else { c == want });
    let day = raw.get(..10).filter(|d| fits(d, "0000-00-00"))?;
    let number = |a: usize, b: usize| day[a..b].parse::<u32>().unwrap_or(0);
    if !(1..=12).contains(&number(5, 7)) || !(1..=31).contains(&number(8, 10)) {
        return None;
    }
    let time = raw.get(10..16).filter(|t| fits(t, "T00:00") && *t < "T24:00" && *t != "T00:00");
    Some(format!("{day}{}", time.unwrap_or("")))
}
fn artists(v: &Value) -> Vec<(ArtistRef, ImageSet)> {
    let of = |a: &Value| {
        let a = a.get("data").unwrap_or(a);
        let name = Some(a.get("profile").map(|p| words(p, &["name"])).unwrap_or_default()).filter(|n| !n.is_empty()).or_else(|| Some(words(a, &["name"])).filter(|n| !n.is_empty()))?;
        let uri = Some(words(a, &["uri"])).filter(|u| u.starts_with("spotify:artist:")).unwrap_or_default();
        let art = ["/visuals/avatarImage", "/visuals/headerImage", "/headerImage/data"].iter().filter_map(|k| a.pointer(k)).map(image_set_from_sources).find(|i| !i.sources.is_empty());
        Some((ArtistRef { uri, name }, art.unwrap_or_default()))
    };
    let all = v.pointer("/artists/items").or_else(|| v.get("artists")).and_then(Value::as_array);
    all.into_iter().flatten().filter_map(of).collect()
}
fn concert(v: &Value) -> Option<Concert> {
    let v = v.get("data").unwrap_or(v);
    let uri = Some(words(v, &["uri"])).filter(|u| u.strip_prefix("spotify:concert:").is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric())))?;
    let at = moment(v, &["/startDateIsoString", "/startDate/isoString", "/date/isoString", "/startDate"])?;
    let (place, hall) = (v.get("location").unwrap_or(&Value::Null), v.pointer("/venue/data").or_else(|| v.get("venue")).unwrap_or(&Value::Null));
    let people = artists(v);
    let art = people.iter().map(|p| &p.1).find(|i| !i.sources.is_empty()).cloned().unwrap_or_default();
    let title = Some(words(v, &["title"])).filter(|t| !t.is_empty()).or_else(|| people.first().map(|p| p.0.name.clone()))?;
    Some(Concert {
        uri,
        title,
        at,
        city: words(place, &["city"]),
        venue: Some(words(place, &["name"])).filter(|n| !n.is_empty()).unwrap_or_else(|| words(hall, &["name"])),
        artists: people.into_iter().map(|p| p.0).collect(),
        art,
        canceled: ["status", "eventStatus"].iter().any(|k| v.get(*k).and_then(Value::as_str).is_some_and(|s| s.to_ascii_uppercase().contains("CANCEL"))),
    })
}
/// Concerts in the order of their days, each of them once.
fn concerts<'a>(all: impl IntoIterator<Item = &'a Value>) -> Vec<Concert> {
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<Concert> = all.into_iter().filter_map(concert).filter(|c| seen.insert(c.uri.clone())).collect();
    out.sort_by(|a, b| a.at.cmp(&b.at));
    out
}
fn list<'a>(v: &'a Value, at: &str) -> impl Iterator<Item = &'a Value> {
    v.pointer(at).and_then(Value::as_array).into_iter().flatten()
}
/// The concerts that the page of an artist comes with.
pub(crate) fn on_tour(artist: &Value) -> Vec<Concert> {
    concerts(list(artist, "/goods/concerts/items").chain(list(artist, "/goods/events/concerts/items")))
}
fn tour(v: &Value) -> Option<Tour> {
    let v = v.get("data").unwrap_or(v);
    let artist = v.get("artistUnion").filter(|a| a.is_object());
    let known = v.pointer("/concerts/concerts/items").is_some() || v.pointer("/nearby/concerts/items").is_some();
    if artist.is_none() && !known {
        return None;
    }
    let by = artist.unwrap_or(&Value::Null);
    let name = by.get("profile").map(|p| words(p, &["name"])).unwrap_or_default();
    let near = concerts(list(v, "/nearby/concerts/items"));
    let mut all = concerts(list(v, "/concerts/concerts/items").chain(list(v, "/nearby/concerts/items")));
    if all.is_empty() {
        all = on_tour(by)
    }
    Some(Tour { artist: ArtistRef { uri: words(by, &["uri"]), name }, near, all })
}
fn events(v: &Value) -> Option<Events> {
    let sections = v.pointer("/data/liveEventsFeed/sections")?.as_array()?;
    let mut out = Events::default();
    let mut picked: Vec<&Value> = Vec::new();
    for s in sections {
        let own = || list(s, "/concerts").chain(list(s, "/concerts/items"));
        let days = list(s, "/sections").filter(|d| d.get("key").and_then(Value::as_str) != Some("venues"));
        if s.get("sections").is_some() || s.get("paginationKey").is_some() {
            out.all.extend(concerts(days.flat_map(|d| list(d, "/concerts").chain(list(d, "/concerts/items"))).chain(own())));
            out.next = s.get("paginationKey").and_then(Value::as_str).filter(|k| !k.is_empty()).map(str::to_owned)
        } else if s.get("key").and_then(Value::as_str).is_some_and(|k| k.starts_with("recommended") || k.starts_with("recently-announced")) {
            picked.extend(own())
        }
    }
    out.picked = concerts(picked);
    Some(out)
}
fn number(v: &Value) -> String {
    match v {
        Value::String(s) => s.trim().to_owned(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}
fn town(v: &Value) -> Option<Town> {
    let v = v.get("data").unwrap_or(v);
    let of = |keys: &[&str]| keys.iter().filter_map(|k| v.get(*k)).map(number).find(|s| !s.is_empty()).unwrap_or_default();
    let (id, place, name) = (of(&["geonameId", "geonameID"]), of(&["geoHash", "geohash"]), of(&["name", "city"]));
    if name.is_empty() || id.is_empty() && place.is_empty() {
        return None;
    }
    let whole = Some(of(&["fullName"])).filter(|w| !w.is_empty()).unwrap_or_else(|| [name.clone(), of(&["region"]), of(&["country"])].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", "));
    Some(Town { id, place, name, whole })
}
fn towns(v: &Value) -> Option<Vec<Town>> {
    let all = v.pointer("/data/concertLocations/items").or_else(|| v.pointer("/data/concertLocations"))?.as_array()?;
    let mut out: Vec<Town> = Vec::new();
    for t in all.iter().filter_map(town) {
        if !out.contains(&t) {
            out.push(t)
        }
    }
    Some(out)
}
/// "45 EUR" from a number and a currency.
fn price(o: &Value) -> String {
    let of = |v: &Value| {
        let n: f64 = number(v).parse().ok().filter(|n| *n > 0.)?;
        Some(if n.fract() == 0. { format!("{n:.0}") } else { format!("{n:.2}") })
    };
    let money = words(o, &["currency", "currencyCode"]);
    match ["minPrice", "price"].iter().filter_map(|k| o.get(*k)).find_map(of) {
        Some(n) if money.len() == 3 => format!("{n} {money}"),
        _ => String::new(),
    }
}
fn offer(o: &Value) -> Option<Offer> {
    let o = o.get("data").unwrap_or(o);
    // They are opened in the browser, so nothing but a page of the web is taken.
    let link = Some(words(o, &["url"])).filter(|u| u.starts_with("https://") && !u.contains(|c: char| c.is_whitespace() || c.is_control()))?;
    let host = link[8..].split(['/', '?', '#']).next().unwrap_or("").trim_start_matches("www.").to_owned();
    let gone = words(o, &["availability", "saleType"]).to_ascii_lowercase().replace(['_', ' '], "").contains("soldout");
    Some(Offer { seller: Some(words(o, &["providerName"])).filter(|n| !n.is_empty()).unwrap_or(host), link, gone, price: price(o) })
}
fn concert_page(v: &Value) -> Option<ConcertPage> {
    let v = v.pointer("/data/concert")?;
    let v = v.get("data").unwrap_or(v);
    let related = ["/relatedConcerts/items", "/relatedConcerts", "/relatedConcerts/concerts/items"].iter().find_map(|k| v.pointer(k)?.as_array());
    let c = concert(v)?;
    let mut offers: Vec<Offer> = Vec::new();
    for o in list(v, "/offers/items").chain(list(v, "/offers")).filter_map(offer) {
        if !offers.contains(&o) {
            offers.push(o)
        }
    }
    // Where there are still tickets comes first.
    offers.sort_by_key(|o| o.gone);
    Some(ConcertPage {
        doors: moment(v, &["/doorsOpenTimeIsoString", "/doorsOpenTime"]).and_then(|d| d.get(11..).map(str::to_owned)).unwrap_or_default(),
        age: v.get("ageRestriction").map(|a| if a.is_object() { words(a, &["label", "name"]) } else { number(a) }).filter(|a| a.len() <= 24).unwrap_or_default(),
        region: v.get("location").map(|l| words(l, &["region", "country"])).unwrap_or_default(),
        artists: artists(v),
        related: concerts(related.into_iter().flatten()).into_iter().filter(|r| r.uri != c.uri).collect(),
        offers,
        concert: c,
    })
}

/// Where the artist `uri` plays, and which of that is near the `place` of a town.
pub async fn load_tour(pf: &Pathfinder, uri: &str, place: &str) -> Result<Tour, SpotifyError> {
    let near = (!place.is_empty()).then_some(place);
    let v = pf.persisted("ArtistConcerts", json!({ "artistUri": uri, "geoHash": near, "includeNearby": near.is_some() })).await?;
    match tour(&v) {
        Some(mut t) => {
            t.artist.uri = uri.to_owned();
            Ok(t)
        }
        None => Err(ensure_no_errors(&v).err().unwrap_or_else(unknown)),
    }
}
pub async fn load_concert(pf: &Pathfinder, uri: &str) -> Result<ConcertPage, SpotifyError> {
    let v = pf.persisted("concert", json!({ "uri": uri, "authenticated": true })).await?;
    concert_page(&v).ok_or_else(|| ensure_no_errors(&v).err().unwrap_or_else(unknown))
}
/// What is on near `town`, between two days ("2027-02-14") if there are some. `next` is where the last answer ended.
pub async fn load_events(pf: &Pathfinder, town: &Town, days: Option<(String, String)>, next: Option<&str>) -> Result<Events, SpotifyError> {
    let some = |s: &str| (!s.is_empty()).then(|| s.to_owned());
    let days = days.map(|(from, to)| json!({ "from": from, "to": to }));
    let asked = json!({ "geoHash": some(&town.place), "geonameId": some(&town.id), "dateRange": days, "conceptUris": null, "radiusInKm": null, "paginationKey": next });
    let v = pf.persisted("concertFeed", asked).await?;
    events(&v).ok_or_else(|| ensure_no_errors(&v).err().unwrap_or_else(unknown))
}
/// Towns with this name.
pub async fn find_towns(pf: &Pathfinder, name: &str) -> Result<Vec<Town>, SpotifyError> {
    let v = pf.persisted("searchConcertLocations", json!({ "query": name })).await?;
    towns(&v).ok_or_else(|| ensure_no_errors(&v).err().unwrap_or_else(unknown))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some(id: &str, at: &str, city: &str) -> Value {
        json!({ "__typename": "ConcertV2ResponseWrapper", "data": {
            "__typename": "ConcertV2", "uri": format!("spotify:concert:{id}"), "title": "Vera Lund", "startDateIsoString": at,
            "location": { "name": "Harbour Hall", "city": city },
            "artists": { "items": [{ "data": { "__typename": "Artist", "uri": "spotify:artist:vera", "profile": { "name": "Vera Lund" }, "visuals": { "avatarImage": { "sources": [{ "url": "https://i.scdn.co/image/ab", "width": 320, "height": 320 }] } } } }] }
        } })
    }
    #[test]
    fn the_time_of_a_concert_is_that_of_its_place() {
        let at = |s: &str| moment(&json!({ "startDateIsoString": s }), &["/startDateIsoString"]);
        assert_eq!(at("2027-02-14T19:30:00-08:00").as_deref(), Some("2027-02-14T19:30"));
        assert_eq!(at("2027-02-14T19:30Z").as_deref(), Some("2027-02-14T19:30"));
        // Midnight is what is there when nobody knows the time.
        assert_eq!(at("2027-02-14T00:00:00").as_deref(), Some("2027-02-14"));
        assert_eq!(at("2027-02-14").as_deref(), Some("2027-02-14"));
        for bad in ["", "soon", "2027-13-01T10:00", "2027-02-00", "14.02.2027 19:30", "2027-02-1\u{e9}"] {
            assert_eq!(at(bad), None, "{bad}")
        }
        let c = Concert { at: "2027-02-14T19:30".into(), ..Default::default() };
        assert_eq!((c.day(), c.time()), ("2027-02-14", "19:30"));
        assert_eq!(Concert { at: "2027-02-14".into(), ..Default::default() }.time(), "");
    }
    #[test]
    fn the_page_of_an_artist_says_where_they_play() {
        let a = json!({ "goods": { "concerts": { "totalCount": 9, "items": [some("b", "2027-03-01T20:00", "Oslo"), some("a", "2027-02-01T20:00", "Bergen"), { "data": { "__typename": "NotFound" } }, some("a", "2027-02-01T20:00", "Bergen")] } } });
        let all = on_tour(&a);
        assert_eq!(all.iter().map(|c| c.city.as_str()).collect::<Vec<_>>(), ["Bergen", "Oslo"]);
        assert_eq!((all[0].venue.as_str(), all[0].artists[0].uri.as_str()), ("Harbour Hall", "spotify:artist:vera"));
        assert!(!all[0].art.sources.is_empty());
        assert!(on_tour(&json!({ "goods": { "concerts": null } })).is_empty() && on_tour(&json!({})).is_empty());
    }
    #[test]
    fn a_tour_has_what_is_near_first() {
        let v = json!({ "data": { "artistUnion": { "uri": "spotify:artist:vera", "profile": { "name": "Vera Lund" } }, "nearby": { "concerts": { "items": [some("b", "2027-03-01T20:00", "Oslo")] } }, "concerts": { "concerts": { "items": [some("a", "2027-02-01T20:00", "Bergen"), some("b", "2027-03-01T20:00", "Oslo")] } } } });
        let t = tour(&v).unwrap();
        assert_eq!((t.artist.name.as_str(), t.near.len(), t.all.len()), ("Vera Lund", 1, 2));
        // Nobody plays, which is something else than an answer that nobody can read.
        assert!(tour(&json!({ "data": { "artistUnion": { "profile": { "name": "Vera Lund" } } } })).unwrap().all.is_empty());
        assert!(tour(&json!({ "data": { "something": 1 } })).is_none());
    }
    #[test]
    fn the_events_of_a_town_are_read() {
        let v = json!({ "data": { "liveEventsFeed": { "sections": [
            { "__typename": "ConcertCarousel", "key": "recommended-events", "concerts": [some("p", "2027-02-03T20:00", "Oslo")] },
            { "__typename": "ConcertCarousel", "key": "recently-viewed", "concerts": [some("q", "2027-02-03T20:00", "Oslo")] },
            { "__typename": "Somethingelse", "key": 7 },
            { "__typename": "AllEvents", "paginationKey": "abc", "sections": [
                { "key": "2027-02-04", "concerts": [some("b", "2027-02-04T20:00", "Oslo")] },
                { "key": "venues", "concerts": [some("x", "2027-02-04T20:00", "Oslo")] },
                { "key": "2027-02-01", "concerts": [some("a", "2027-02-01T20:00", "Oslo")] },
            ] },
        ] } } });
        let e = events(&v).unwrap();
        let ids = |l: &[Concert]| l.iter().map(|c| c.uri.rsplit(':').next().unwrap().to_owned()).collect::<Vec<_>>();
        assert_eq!((ids(&e.picked), ids(&e.all), e.next.as_deref()), (vec!["p".to_owned()], vec!["a".to_owned(), "b".to_owned()], Some("abc")));
        assert!(events(&json!({ "data": { "liveEventsFeed": { "sections": [] } } })).unwrap().all.is_empty());
        assert!(events(&json!({ "data": {} })).is_none());
    }
    #[test]
    fn towns_are_read_with_numbers_or_words() {
        let v = json!({ "data": { "concertLocations": { "items": [
            { "geonameId": 2950159, "geoHash": "u33d", "name": "Berlin", "country": "Germany", "fullName": "Berlin, Berlin, DE" },
            { "geonameId": "4500", "name": "Berlin", "region": "New Hampshire", "country": "US" },
            { "name": "Nowhere" },
        ] } } });
        let t = towns(&v).unwrap();
        assert_eq!((t.len(), t[0].id.as_str(), t[0].place.as_str(), t[0].whole.as_str()), (2, "2950159", "u33d", "Berlin, Berlin, DE"));
        assert_eq!(t[1].whole, "Berlin, New Hampshire, US");
        assert!(towns(&json!({ "data": null })).is_none());
        // It is kept as it is, and an older or newer file still opens.
        let kept: Town = serde_json::from_str(&serde_json::to_string(&t[0]).unwrap()).unwrap();
        assert_eq!(kept, t[0]);
        assert_eq!(serde_json::from_str::<Town>(r#"{"name":"Oslo","more":1}"#).unwrap().name, "Oslo");
    }
    #[test]
    fn the_page_of_a_concert_is_read() {
        let mut v = some("a", "2027-02-01T20:00:00+01:00", "Oslo")["data"].clone();
        v["doorsOpenTimeIsoString"] = json!("2027-02-01T19:00:00+01:00");
        v["ageRestriction"] = json!("18+");
        v["offers"] = json!({ "items": [
            { "providerName": "Late Tickets", "url": "https://late.example/1", "availability": "SoldOut", "minPrice": "30", "currency": "EUR" },
            { "providerName": "", "url": "https://www.tickets.example/show?x=1", "minPrice": 45.5, "currency": "EUR" },
            { "providerName": "Bad", "url": "javascript:alert(1)" },
            { "providerName": "Bad", "url": "file:///c:/x.exe" },
            { "providerName": "Bad" },
        ] });
        v["relatedConcerts"] = json!({ "items": [some("a", "2027-02-01T20:00", "Oslo"), some("c", "2027-02-02T20:00", "Oslo")] });
        let p = concert_page(&json!({ "data": { "concert": v } })).unwrap();
        assert_eq!((p.doors.as_str(), p.age.as_str(), p.concert.time()), ("19:00", "18+", "20:00"));
        assert_eq!(p.offers.iter().map(|o| (o.seller.as_str(), o.price.as_str(), o.gone)).collect::<Vec<_>>(), [("tickets.example", "45.50 EUR", false), ("Late Tickets", "30 EUR", true)]);
        assert_eq!((p.related.len(), p.artists.len()), (1, 1));
        assert!(!p.concert.canceled);
        v["status"] = json!("Cancelled");
        assert!(concert_page(&json!({ "data": { "concert": v } })).unwrap().concert.canceled);
        assert!(concert_page(&json!({ "data": { "concert": { "__typename": "NotFound" } } })).is_none());
    }
}
