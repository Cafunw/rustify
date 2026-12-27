//! Songs that are passed over where the listener did not pick them: whole kinds of them, those of some artists, and
//! those the listener has already. Spotify does not say of what kind a song is, so that is read from its title.
use rustify_core::catalog::Track;
use std::collections::HashSet;
use std::sync::Arc;

/// Several kinds of songs, each of them a bit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Kinds(pub u16);

impl Kinds {
    pub const LIVE: Self = Self(1);
    pub const REMIX: Self = Self(1 << 1);
    pub const ACOUSTIC: Self = Self(1 << 2);
    pub const INSTRUMENTAL: Self = Self(1 << 3);
    pub const RADIO_EDIT: Self = Self(1 << 4);
    /// Played faster or slower than the original.
    pub const SPEED: Self = Self(1 << 5);
    pub const CHRISTMAS: Self = Self(1 << 6);
    pub const EXPLICIT: Self = Self(1 << 7);
    /// Those the listener has liked already.
    pub const KNOWN: Self = Self(1 << 8);
    /// The ones a list can consist of on purpose. Such a list is not emptied by its own kind.
    const OF_LISTS: Self = Self(0x7f);

    pub fn has(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
    pub fn toggle(&mut self, other: Self) {
        self.0 ^= other.0
    }
    /// What the title, the album and Spotify say about this song. Never [`Self::KNOWN`].
    pub fn of(t: &Track) -> Self {
        let mut out = 0;
        let album = t.album.as_ref().map_or("", |a| a.name.as_str());
        for part in remarks(&t.title) {
            out |= remark(&part)
        }
        // Songs of a concert often say so only on the cover. A remix album has the original on it too.
        for part in remarks(album) {
            out |= remark(&part) & (Self::LIVE.0 | Self::ACOUSTIC.0 | Self::INSTRUMENTAL.0)
        }
        let album = words(album);
        if [" live at ", " live from ", " unplugged "].iter().any(|w| album.contains(w)) {
            out |= if album.contains(" unplugged ") { Self::ACOUSTIC.0 | Self::LIVE.0 } else { Self::LIVE.0 }
        }
        let title = words(&t.title);
        if CHRISTMAS.iter().any(|w| title.contains(w) || album.contains(w)) {
            out |= Self::CHRISTMAS.0
        }
        if t.explicit {
            out |= Self::EXPLICIT.0
        }
        Self(out)
    }
}

/// Words that are only sung about around Christmas, with a space on each side.
const CHRISTMAS: [&str; 24] = [
    " christmas ", " xmas ", " santa ", " jingle bell ", " jingle bells ", " noel ", " noël ", " navidad ", " weihnacht ", " weihnachten ", " weihnachts ", " natale ",
    " silent night ", " sleigh ", " winter wonderland ", " rudolph ", " mistletoe ", " deck the halls ", " little drummer boy ", " noche de paz ", " stille nacht ",
    " holly jolly ", " рождество ", " новый год ",
];

/// The letters and digits of `s` in small letters, with one space around each word and at both ends.
fn words(s: &str) -> String {
    let mut out = String::from(" ");
    for c in s.chars().flat_map(char::to_lowercase) {
        // "Rock'n'roll" and "don't" are one word each.
        if c.is_alphanumeric() {
            out.push(c)
        } else if !out.ends_with(' ') && !matches!(c, '\'' | '’') {
            out.push(' ')
        }
    }
    if !out.ends_with(' ') {
        out.push(' ')
    }
    out
}
/// What a title says about the recording and not about the song: the parts in brackets and those behind a dash.
fn remarks(title: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = title;
    while let Some(at) = rest.find(['(', '[']) {
        let inner = &rest[at + 1..];
        let end = inner.find([')', ']']).unwrap_or(inner.len());
        out.push(words(&inner[..end]));
        rest = &inner[end..]
    }
    out.extend(title.split(" - ").skip(1).map(words));
    out
}
/// The kinds that one of those parts names.
fn remark(s: &str) -> u16 {
    let any = |list: &[&str]| list.iter().any(|w| s.contains(w));
    let mut out = 0;
    // "Live" can be what one does, too: "(I Just Want to) Live Your Dream".
    let lives = s.find(" live ").is_some_and(|at| {
        let next = s[at + 6..].split(' ').next().unwrap_or_default();
        !matches!(next, "your" | "my" | "our" | "for" | "and" | "it" | "like" | "without" | "a" | "to" | "forever" | "again")
    });
    if lives || any(&[" en vivo ", " ao vivo ", " en directo ", " dal vivo ", " in concert ", " en concert "]) {
        out |= Kinds::LIVE.0
    }
    // The mix of the original is the song itself.
    let mixed = s.split(" mix ").next().filter(|b| b.len() < s.len()).and_then(|b| b.split_whitespace().last());
    let mixed = mixed.is_some_and(|w| !matches!(w, "original" | "radio" | "album" | "single" | "extended" | "mono" | "stereo" | "main" | "full" | "final" | "the" | "new" | "a"));
    if mixed || any(&[" remix ", " remixed ", " rework ", " reworked ", " bootleg ", " mashup "]) {
        out |= Kinds::REMIX.0
    }
    if any(&[" acoustic ", " unplugged ", " stripped ", " acústico ", " acústica ", " acoustique ", " akustisch ", " akustik ", " акустика "]) {
        out |= Kinds::ACOUSTIC.0
    }
    if any(&[" instrumental ", " instrumentals ", " karaoke ", " backing track ", " strumentale ", " instrumentale "]) {
        out |= Kinds::INSTRUMENTAL.0
    }
    if any(&[" radio edit ", " radio mix ", " radio version ", " radio cut "]) {
        out |= Kinds::RADIO_EDIT.0
    }
    if any(&[" sped up ", " speed up ", " slowed ", " nightcore "]) {
        out |= Kinds::SPEED.0
    }
    out
}

/// What the listener does not want to hear without having picked it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rules {
    pub kinds: Kinds,
    /// Songs that one of these artists is named first on, unless it is among the `spared` ones.
    pub artists: Arc<HashSet<String>>,
    pub spared: Arc<HashSet<String>>,
    /// The songs that are liked. They go with [`Kinds::KNOWN`].
    pub known: Arc<HashSet<String>>,
    /// The list these rules are for, besides the similar songs behind any list, and whether it is one of the
    /// listener's own. Of such a one only kinds are left out: they chose its artists, and they know its songs.
    pub list: Option<(String, bool)>,
}
impl Rules {
    fn hits(&self, kinds: Kinds, t: &Track) -> bool {
        kinds.has(Kinds::KNOWN) && self.known.contains(&t.uri) || kinds.0 & !Kinds::KNOWN.0 != 0 && Kinds::of(t).has(kinds)
    }
    fn by(&self, t: &Track) -> bool {
        !self.artists.is_empty() && t.artists.first().is_some_and(|a| self.artists.contains(&a.uri) && !self.spared.contains(&a.uri))
    }
    /// Whether one of the similar songs is passed over.
    pub fn leave(&self, t: &Track) -> bool {
        self.hits(self.kinds, t) || self.by(t)
    }
    /// Which songs of the list `uri` are passed over. A list that consists of live songs keeps them, and one of
    /// which nothing would be left stays whole.
    pub fn leave_of(&self, uri: &str, tracks: &[Track]) -> HashSet<String> {
        let Some((_, own)) = self.list.as_ref().filter(|l| l.0 == uri) else { return HashSet::new() };
        let mut kinds = self.kinds;
        if *own {
            kinds.0 &= !Kinds::KNOWN.0
        }
        if !kinds.is_empty() {
            let of: Vec<Kinds> = tracks.iter().map(Kinds::of).collect();
            for bit in (0..16).map(|n| Kinds(1 << n)).filter(|k| k.has(Kinds::OF_LISTS)) {
                if of.iter().filter(|k| k.has(bit)).count() * 2 >= tracks.len() {
                    kinds.0 &= !bit.0
                }
            }
        }
        let stays = |t: &Track| t.narration.is_some() || t.uri.is_empty() || !self.hits(kinds, t) && (*own || !self.by(t));
        if !tracks.iter().any(stays) {
            return HashSet::new();
        }
        tracks.iter().filter(|t| !stays(t)).map(|t| t.uri.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustify_core::catalog::{AlbumRef, ArtistRef};

    fn of(title: &str) -> Kinds {
        Kinds::of(&Track { title: title.into(), ..Default::default() })
    }
    #[test]
    fn titles_tell_the_kind_of_a_song() {
        for title in ["Undertow - Live", "Undertow (Live at the Old Observatory)", "Undertow [Live]", "Undertow - Recorded Live in Oslo / 2019", "Undertow - En Vivo", "Undertow (BBC Live Lounge)"] {
            assert_eq!(of(title), Kinds::LIVE, "{title}")
        }
        for title in ["Undertow - Teo Marsh Remix", "Undertow (Night Ferry Mix)", "Undertow - Club Mix", "Undertow (Remixed by Oda)"] {
            assert_eq!(of(title), Kinds::REMIX, "{title}")
        }
        assert_eq!(of("Undertow - Acoustic Version"), Kinds::ACOUSTIC);
        assert_eq!(of("Undertow (Karaoke Version)"), Kinds::INSTRUMENTAL);
        assert_eq!(of("Undertow - Radio Edit"), Kinds::RADIO_EDIT);
        assert_eq!(of("Undertow - Radio Mix"), Kinds::RADIO_EDIT);
        assert_eq!(of("Undertow (slowed + reverb)"), Kinds::SPEED);
        assert_eq!(of("Undertow - Sped Up"), Kinds::SPEED);
        assert_eq!(of("Undertow - Acoustic / Live"), Kinds(Kinds::ACOUSTIC.0 | Kinds::LIVE.0));
        assert_eq!(of("Last Christmas"), Kinds::CHRISTMAS);
    }
    #[test]
    fn a_word_in_the_name_of_a_song_is_not_its_kind() {
        for title in [
            "Live Forever", "Long Live", "Alive", "Live and Let Die", "Learning to Live (Live Your Dream)", "Remix to Ignition", "In the Mix", "Acoustic", "Instrumental", "Undertow - Original Mix",
            "Undertow (feat. Oda)", "Undertow - 2011 Remaster", "Undertow - Extended Mix", "Santander", "Undertow (Oliver's Theme)", "Radio Ga Ga", "Undertow - Mix",
        ] {
            assert_eq!(of(title), Kinds::default(), "{title}")
        }
    }
    #[test]
    fn the_album_tells_what_the_title_leaves_out() {
        let on = |album: &str| Kinds::of(&Track { title: "Undertow".into(), album: Some(AlbumRef { name: album.into(), uri: String::new() }), ..Default::default() });
        assert_eq!(on("Live at the Old Observatory"), Kinds::LIVE);
        assert_eq!(on("Harbour Glass (Live)"), Kinds::LIVE);
        assert_eq!(on("MTV Unplugged"), Kinds(Kinds::LIVE.0 | Kinds::ACOUSTIC.0));
        assert_eq!(on("A Very Quiet Christmas"), Kinds::CHRISTMAS);
        assert_eq!(on("Harbour Glass (Remixes)"), Kinds::default());
        assert_eq!(on("Harbour Glass (Teo Marsh Remix)"), Kinds::default(), "the original is on it too");
        assert_eq!(on("How We Live"), Kinds::default());
    }

    fn song(title: &str, by: &str) -> Track {
        Track { uri: format!("spotify:track:{title}"), title: title.into(), artists: vec![ArtistRef { uri: format!("spotify:artist:{by}"), name: by.into() }], playable: true, ..Default::default() }
    }
    fn gone(rules: &Rules, tracks: &[Track]) -> Vec<usize> {
        let gone = rules.leave_of("spotify:playlist:x", tracks);
        (0..tracks.len()).filter(|i| gone.contains(&tracks[*i].uri)).collect()
    }
    #[test]
    fn a_list_keeps_what_it_is_made_of() {
        let mut rules = Rules { kinds: Kinds(Kinds::LIVE.0 | Kinds::REMIX.0), list: Some(("spotify:playlist:x".into(), false)), ..Default::default() };
        let mixed = [song("a", "a"), song("b - Live", "a"), song("c", "b"), song("d (Oda Remix)", "b"), song("e", "b")];
        assert_eq!(gone(&rules, &mixed), [1, 3]);
        assert!(rules.leave_of("spotify:playlist:y", &mixed).is_empty(), "another list");
        // Songs of a concert, with a remix among them.
        let concert = [song("a - Live", "a"), song("b - Live", "a"), song("c (Oda Remix)", "a")];
        assert_eq!(gone(&rules, &concert), [2]);
        assert!(rules.leave(&concert[0]), "similar songs are no list");
        rules.artists = Arc::new(["spotify:artist:b".to_owned()].into());
        assert_eq!(gone(&rules, &mixed), [1, 2, 3, 4]);
        assert_eq!(gone(&rules, &mixed[2..]), [] as [usize; 0], "nothing would be left");
        rules.list.as_mut().unwrap().1 = true;
        assert_eq!(gone(&rules, &mixed), [1, 3], "the listener chose the artists of their own list");
    }
    #[test]
    fn songs_of_some_artists_are_left_out_of_the_lists_of_others() {
        let mut rules = Rules { artists: Arc::new(["spotify:artist:a".to_owned(), "spotify:artist:b".to_owned()].into()), list: Some(("spotify:playlist:x".into(), false)), ..Default::default() };
        let mut tracks = [song("1", "a"), song("2", "b"), song("3", "c")];
        // Somebody else made this one, with one of them as a guest.
        tracks[2].artists.push(ArtistRef { uri: "spotify:artist:a".into(), name: "a".into() });
        assert_eq!(gone(&rules, &tracks), [0, 1]);
        rules.spared = Arc::new(["spotify:artist:b".to_owned()].into());
        assert_eq!(gone(&rules, &tracks), [0]);
        assert!(rules.leave(&tracks[0]) && !rules.leave(&tracks[1]) && !rules.leave(&tracks[2]));
        rules.list.as_mut().unwrap().1 = true;
        assert!(gone(&rules, &tracks).is_empty(), "the listener put them there");
    }
    #[test]
    fn songs_that_are_known_are_left_out_of_the_lists_of_others() {
        let mut rules = Rules { kinds: Kinds::KNOWN, list: Some(("spotify:playlist:x".into(), false)), known: Arc::new(["spotify:track:a".to_owned(), "spotify:track:b".to_owned()].into()), ..Default::default() };
        let tracks = [song("a", "a"), song("b", "a"), song("c", "a")];
        assert_eq!(gone(&rules, &tracks), [0, 1], "also when they are most of it");
        assert!(rules.leave(&tracks[0]) && !rules.leave(&tracks[2]));
        rules.list.as_mut().unwrap().1 = true;
        assert!(gone(&rules, &tracks).is_empty());
    }
}
