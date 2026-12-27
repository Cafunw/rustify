//! Rules that say which songs are meant: those that a list on a page is narrowed down to, and those that fill a
//! playlist by itself. What a rule asks about a song is known somewhere else, and may still be on its way.
use super::*;
use rustify_core::{mix::Tempo, moods::{Mood, Wanted}};
use serde::{de::DeserializeOwned, Deserialize, Deserializer, Serialize};

/// What is asked about a song.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Test {
    /// It came out in one of these years.
    Years(u16, u16),
    /// One of the chips of Spotify belongs to it: the name of that, and what it looks for.
    Mood(String, String),
    /// The listener gave it this tag, or at least so many stars.
    Tag(String),
    Stars(u8),
    /// It was played on this computer within so many days, or at least so often.
    Heard(u32),
    Plays(u32),
    /// It came into its list within so many days.
    Added(u32),
    Tempo(u16, u16),
    Key(String),
    /// It is in this list: the address of that, and its name.
    In(String, String),
}
/// What belongs together. A song has to fit one rule of each kind that there is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Years,
    Moods,
    Tags,
    Stars,
    Heard,
    Plays,
    Added,
    Tempo,
    Keys,
    Lists,
}
impl Kind {
    pub const ALL: [Self; 10] = [Self::Years, Self::Moods, Self::Tags, Self::Stars, Self::Heard, Self::Plays, Self::Added, Self::Tempo, Self::Keys, Self::Lists];
    pub fn label(self) -> &'static str {
        match self {
            Self::Years => tr("Release year"),
            Self::Moods => tr("Moods and genres"),
            Self::Tags => tr("Your tags"),
            Self::Stars => tr("Your stars"),
            Self::Heard => tr("Last played"),
            Self::Plays => tr("Your plays"),
            Self::Added => tr("Date added"),
            Self::Tempo => tr("BPM"),
            Self::Keys => tr("Key"),
            Self::Lists => tr("In playlists"),
        }
    }
    /// Whether a song can fit more than one of them at once, so that it makes a difference to ask for all.
    pub fn joins(self) -> bool {
        matches!(self, Self::Moods | Self::Tags | Self::Lists)
    }
}
impl Test {
    pub fn kind(&self) -> Kind {
        match self {
            Self::Years(..) => Kind::Years,
            Self::Mood(..) => Kind::Moods,
            Self::Tag(_) => Kind::Tags,
            Self::Stars(_) => Kind::Stars,
            Self::Heard(_) => Kind::Heard,
            Self::Plays(_) => Kind::Plays,
            Self::Added(_) => Kind::Added,
            Self::Tempo(..) => Kind::Tempo,
            Self::Key(_) => Kind::Keys,
            Self::In(..) => Kind::Lists,
        }
    }
    /// Whether it asks for the same as the other. A list can have another name by now.
    pub fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::In(a, _), Self::In(b, _)) | (Self::Mood(_, a), Self::Mood(_, b)) => a == b,
            _ => self == other,
        }
    }
}
/// So many days in words, in months where they are that.
pub fn span(days: u32, day: [&str; 2], month: [&str; 2]) -> String {
    let (n, [one, many]) = if days >= 30 { (days / 30, month) } else { (days, day) };
    // A year has a few days more than twelve of them.
    i18n::tn(one, many, n as u64)
}
fn range(a: u16, b: u16) -> String {
    if a == b { a.to_string() } else { format!("{a}–{b}") }
}
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rule {
    pub test: Test,
    /// Everything but this.
    #[serde(default)]
    pub not: bool,
}
impl Rule {
    pub fn label(&self) -> String {
        let not = |s: &str| if self.not { tf("Not {what}", &[("what", s)]) } else { s.to_owned() };
        match &self.test {
            Test::Years(a, b) => not(&range(*a, *b)),
            Test::Mood(name, _) | Test::Tag(name) => not(name),
            Test::Stars(1) if self.not => tr("Without stars").into(),
            Test::Stars(n) if self.not => i18n::tn("Less than {count} star", "Less than {count} stars", *n as u64),
            Test::Stars(n) => i18n::tn("{count} star or more", "{count} stars or more", *n as u64),
            Test::Heard(d) if self.not => span(*d, ["Not played for a day", "Not played for {count} days"], ["Not played for a month", "Not played for {count} months"]),
            Test::Heard(d) => span(*d, ["Played in the last day", "Played in the last {count} days"], ["Played in the last month", "Played in the last {count} months"]),
            Test::Plays(1) if self.not => tr("Never played").into(),
            Test::Plays(n) if self.not => i18n::tn("Played less than {count} time", "Played less than {count} times", *n as u64),
            Test::Plays(n) => i18n::tn("Played {count} time or more", "Played {count} times or more", *n as u64),
            Test::Added(d) if self.not => span(*d, ["Added more than a day ago", "Added more than {count} days ago"], ["Added more than a month ago", "Added more than {count} months ago"]),
            Test::Added(d) => span(*d, ["Added in the last day", "Added in the last {count} days"], ["Added in the last month", "Added in the last {count} months"]),
            Test::Tempo(a, b) => not(&format!("{} {}", range(*a, *b), tr("BPM"))),
            Test::Key(k) => not(k),
            Test::In(uri, _) if pages::is_liked(uri) => not(tr("Liked Songs")),
            Test::In(_, name) => not(name),
        }
    }
}

/// Reads a list without those entries that only a later version understands, instead of losing all settings to them.
pub fn known<'de, D: Deserializer<'de>, T: DeserializeOwned>(from: D) -> Result<Vec<T>, D::Error> {
    let all = Vec::<serde_json::Value>::deserialize(from)?;
    Ok(all.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect())
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rules {
    pub all: Vec<Rule>,
    /// Of these kinds a song has to fit all rules, and not only one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub every: Vec<Kind>,
}
impl Rules {
    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }
    pub fn of(&self, kind: Kind) -> impl Iterator<Item = &Rule> {
        self.all.iter().filter(move |r| r.test.kind() == kind)
    }
    pub fn asks(&self, kind: Kind) -> bool {
        self.of(kind).next().is_some()
    }
    /// Whether this is asked for, and whether the other way round.
    pub fn state(&self, test: &Test) -> Option<bool> {
        self.all.iter().find(|r| r.test.same(test)).map(|r| r.not)
    }
    /// The next press on something: it is asked for, then everything but that, and then it does not matter again.
    pub fn turn(&mut self, test: Test) {
        match self.all.iter().position(|r| r.test.same(&test)) {
            Some(at) if self.all[at].not => _ = self.all.remove(at),
            Some(at) => self.all[at].not = true,
            None => self.all.push(Rule { test, not: false }),
        }
    }
    /// The same where a kind has only one rule at a time.
    pub fn turn_only(&mut self, test: Test) {
        match self.state(&test) {
            Some(_) => self.turn(test),
            None => self.only(test.kind(), Some(Rule { test, not: false })),
        }
    }
    /// Puts one rule in the place of all others of its kind.
    pub fn only(&mut self, kind: Kind, rule: Option<Rule>) {
        let at = self.all.iter().position(|r| r.test.kind() == kind).unwrap_or(self.all.len());
        self.all.retain(|r| r.test.kind() != kind);
        if let Some(rule) = rule {
            self.all.insert(at.min(self.all.len()), rule)
        }
    }
    pub fn toggle_every(&mut self, kind: Kind) {
        match self.every.iter().position(|k| *k == kind) {
            Some(at) => _ = self.every.remove(at),
            None => self.every.push(kind),
        }
    }
    /// What the rules of one kind say together, or nothing without one.
    pub fn told(&self, kind: Kind) -> String {
        let all: Vec<String> = self.of(kind).map(Rule::label).collect();
        all.join(", ")
    }
    pub fn label(&self) -> String {
        self.all.iter().map(Rule::label).collect::<Vec<_>>().join(", ")
    }
}

/// What is known about a song. Where the outer of two is missing that has not come yet, and where the inner one is
/// there is nothing to know.
pub struct Song<'a> {
    /// Days since 1970.
    pub added: Option<i64>,
    /// A day like 20110304.
    pub released: Option<Option<u32>>,
    /// What Spotify calls it.
    pub moods: Option<&'a [String]>,
    pub tags: &'a [Arc<str>],
    pub stars: u8,
    /// How often it was played here, and the day of the last time.
    pub plays: Option<(u32, Option<i64>)>,
    pub tempo: Option<Option<&'a Tempo>>,
    pub within: &'a dyn Fn(&str) -> Option<bool>,
}
/// Rules that are ready for many songs.
pub struct Sieve<'a> {
    rules: &'a Rules,
    /// What the chips of Spotify look for, next to their rules.
    wanted: Vec<Option<Wanted>>,
    /// The rules of a kind that are not turned round, and whether a song has to fit all of them.
    groups: Vec<(bool, Vec<usize>)>,
    today: i64,
}
impl<'a> Sieve<'a> {
    pub fn new(rules: &'a Rules, today: i64) -> Self {
        let wanted = rules.all.iter().map(|r| match &r.test {
            Test::Mood(title, query) => Some(Mood { title: title.clone(), query: query.clone() }.wanted()),
            _ => None,
        });
        let of = |k: Kind| rules.all.iter().enumerate().filter(move |(_, r)| !r.not && r.test.kind() == k).map(|(n, _)| n).collect::<Vec<_>>();
        let groups = Kind::ALL.iter().map(|k| (rules.every.contains(k), of(*k))).filter(|g| !g.1.is_empty());
        Self { rules, wanted: wanted.collect(), groups: groups.collect(), today }
    }
    /// Whether the song is what this rule asks for. Nothing if that is not known yet.
    fn holds(&self, n: usize, s: &Song) -> Option<bool> {
        let lately = |day: Option<i64>, days: u32| day.is_some_and(|d| self.today - d < days as i64);
        Some(match &self.rules.all[n].test {
            Test::Years(a, b) => s.released?.is_some_and(|d| (*a..=*b).contains(&((d / 10_000) as u16))),
            Test::Mood(..) => self.wanted[n].as_ref().is_some_and(|w| s.moods.is_some_and(|tags| w.fits(tags))) || s.moods.map(|_| false)?,
            Test::Tag(tag) => s.tags.iter().any(|t| **t == **tag),
            Test::Stars(n) => s.stars >= *n,
            Test::Heard(days) => lately(s.plays?.1, *days),
            Test::Plays(n) => s.plays?.0 >= *n,
            Test::Added(days) => lately(s.added, *days),
            Test::Tempo(a, b) => s.tempo?.is_some_and(|t| (*a..=*b).contains(&(t.bpm.round() as u16))),
            Test::Key(key) => s.tempo?.is_some_and(|t| t.key == *key),
            Test::In(uri, _) => (s.within)(uri)?,
        })
    }
    /// Whether the song is meant. Nothing if that depends on what is not known yet.
    pub fn fits(&self, s: &Song) -> Option<bool> {
        let mut sure = true;
        for n in (0..self.rules.all.len()).filter(|n| self.rules.all[*n].not) {
            match self.holds(n, s) {
                Some(true) => return Some(false),
                Some(false) => (),
                None => sure = false,
            }
        }
        for (every, group) in &self.groups {
            let mut all = group.iter().map(|n| self.holds(*n, s));
            let mut open = false;
            // One that is not known yet matters only if none of the others decides it.
            let decided = all.any(|h| {
                open |= h.is_none();
                h == Some(!every)
            });
            match (decided, open) {
                (true, _) if *every => return Some(false),
                (true, _) => (),
                (false, true) => sure = false,
                (false, false) if *every => (),
                (false, false) => return Some(false),
            }
        }
        sure.then_some(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(test: Test) -> Rule {
        Rule { test, not: false }
    }
    fn not(test: Test) -> Rule {
        Rule { test, not: true }
    }
    fn rules(all: &[Rule]) -> Rules {
        Rules { all: all.to_vec(), every: Vec::new() }
    }
    const TODAY: i64 = 20_000;
    fn fits(r: &Rules, s: &Song) -> Option<bool> {
        Sieve::new(r, TODAY).fits(s)
    }
    fn mood(tag: &str) -> Test {
        Test::Mood(tag.into(), format!("tags contains {tag}"))
    }
    fn tag(t: &str) -> Test {
        Test::Tag(t.into())
    }

    #[test]
    fn rules_of_one_kind_are_choices_and_kinds_add_up() {
        let (moods, tags) = (["sad".to_owned(), "piano".to_owned()], [Arc::from("late"), Arc::from("car")]);
        let tempo = Tempo { bpm: 119.6, key: "8A".into(), color: None };
        let within = |u: &str| Some(u == "a");
        let s = Song { added: Some(TODAY - 10), released: Some(Some(19990412)), moods: Some(&moods), tags: &tags, stars: 4, plays: Some((3, Some(TODAY - 40))), tempo: Some(Some(&tempo)), within: &within };
        assert_eq!(fits(&Rules::default(), &s), Some(true));
        for (r, want) in [
            (vec![rule(mood("sad")), rule(mood("rock"))], true),
            (vec![rule(mood("rock"))], false),
            (vec![rule(mood("sad")), rule(Test::Years(1990, 1999)), rule(Test::Stars(4))], true),
            (vec![rule(mood("sad")), rule(Test::Years(2000, 2010))], false),
            (vec![rule(mood("sad")), not(mood("piano"))], false),
            (vec![not(Test::Years(2000, 2010)), not(Test::Stars(5)), not(tag("home"))], true),
            (vec![rule(Test::Heard(30))], false),
            (vec![not(Test::Heard(30)), rule(Test::Plays(3))], true),
            (vec![rule(Test::Plays(4))], false),
            (vec![rule(Test::Added(11)), not(Test::Added(10))], true),
            (vec![rule(Test::Tempo(120, 130)), rule(Test::Key("8A".into()))], true),
            (vec![rule(Test::Tempo(100, 119))], false),
            (vec![rule(Test::In("a".into(), "A".into())), not(Test::In("b".into(), "B".into()))], true),
            (vec![rule(Test::In("b".into(), "B".into()))], false),
        ] {
            assert_eq!(fits(&rules(&r), &s), Some(want), "{r:?}")
        }
        let mut both = rules(&[rule(tag("late")), rule(tag("home"))]);
        assert_eq!(fits(&both, &s), Some(true));
        both.toggle_every(Kind::Tags);
        assert_eq!(fits(&both, &s), Some(false), "all of them now");
        both.all[1].test = tag("car");
        assert_eq!(fits(&both, &s), Some(true));
        both.toggle_every(Kind::Tags);
        assert!(both.every.is_empty());
    }
    #[test]
    fn what_is_not_known_yet_is_only_waited_for_if_it_decides() {
        let within = |_: &str| None;
        let s = Song { added: None, released: None, moods: None, tags: &[], stars: 0, plays: None, tempo: None, within: &within };
        for t in [Test::Years(1, 2), mood("sad"), Test::Heard(1), Test::Plays(1), Test::Tempo(1, 2), Test::Key("1A".into()), Test::In("a".into(), "".into())] {
            assert_eq!(fits(&rules(&[rule(t.clone())]), &s), None);
            assert_eq!(fits(&rules(&[not(t.clone())]), &s), None);
            assert_eq!(fits(&rules(&[rule(t), rule(Test::Stars(1))]), &s), Some(false));
        }
        // A song without a tempo is not among those with one, but among all others.
        let s = Song { tempo: Some(None), ..s };
        assert_eq!(fits(&rules(&[rule(Test::Tempo(1, 999))]), &s), Some(false));
        assert_eq!(fits(&rules(&[not(Test::Tempo(1, 999))]), &s), Some(true));
        let some = |u: &str| (u == "a").then_some(true);
        let s = Song { within: &some, ..s };
        let mut r = rules(&[rule(Test::In("b".into(), "".into())), rule(Test::In("a".into(), "".into()))]);
        assert_eq!(fits(&r, &s), Some(true), "one is enough");
        r.toggle_every(Kind::Lists);
        assert_eq!(fits(&r, &s), None);
    }
    #[test]
    fn a_second_press_turns_a_rule_round_and_a_third_lets_go_of_it() {
        let mut r = Rules::default();
        r.turn(mood("sad"));
        r.turn(mood("calm"));
        r.turn(mood("sad"));
        assert_eq!((r.state(&mood("sad")), r.state(&mood("calm"))), (Some(true), Some(false)));
        r.turn(mood("sad"));
        assert_eq!((r.state(&mood("sad")), r.all.len()), (None, 1));
        r.turn(Test::In("a".into(), "Old".into()));
        assert_eq!(r.state(&Test::In("a".into(), "New".into())), Some(false));
        for (days, want) in [(30, Some(false)), (90, Some(false)), (90, Some(true)), (90, None)] {
            r.turn_only(Test::Heard(days));
            assert_eq!(r.state(&Test::Heard(days)), want);
            assert!(r.of(Kind::Heard).count() <= 1)
        }
        r.only(Kind::Years, Some(rule(Test::Years(1980, 1989))));
        r.only(Kind::Moods, None);
        i18n::set(i18n::Language::English);
        assert_eq!(r.label(), "Old, 1980–1989");
    }
    #[test]
    fn rules_are_kept_and_those_of_a_later_version_do_no_harm() {
        #[derive(Default, PartialEq, Debug, Serialize, Deserialize)]
        struct All(#[serde(deserialize_with = "known")] Vec<Rules>);
        let mut r = rules(&[rule(Test::Years(1990, 1999)), not(mood("sad")), rule(Test::In("a".into(), "A".into()))]);
        r.every.push(Kind::Moods);
        let text = serde_json::to_string(&All(vec![r.clone()])).unwrap();
        assert_eq!(serde_json::from_str::<All>(&text).unwrap(), All(vec![r]));
        // Without the rule that is not understood it would be another filter, so all of it stays out.
        let later = r#"[{"all":[{"test":{"smell":3}}]},{"all":[{"test":{"stars":3}}],"new":1}]"#;
        assert_eq!(serde_json::from_str::<All>(later).unwrap(), All(vec![rules(&[rule(Test::Stars(3))])]));
    }
    #[test]
    fn rules_say_what_they_mean() {
        i18n::set(i18n::Language::English);
        for (r, want) in [
            (not(Test::Years(2001, 2001)), "Not 2001"),
            (rule(Test::Stars(1)), "1 star or more"),
            (not(Test::Stars(1)), "Without stars"),
            (not(Test::Stars(3)), "Less than 3 stars"),
            (rule(Test::Heard(7)), "Played in the last 7 days"),
            (not(Test::Heard(365)), "Not played for 12 months"),
            (not(Test::Plays(1)), "Never played"),
            (rule(Test::Added(30)), "Added in the last month"),
            (rule(Test::Tempo(118, 124)), "118–124 BPM"),
        ] {
            assert_eq!(r.label(), want)
        }
    }
}
