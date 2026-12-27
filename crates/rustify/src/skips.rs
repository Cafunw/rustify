//! Kinds of songs that are passed over where the listener did not pick them: in radio, among similar songs and in
//! playlists. The player does it, by the rules that it gets from here.
use super::*;
use rustify_player::{Kinds, Rules};

const KINDS: [(Kinds, &str); 9] = [
    (Kinds::LIVE, "Live"),
    (Kinds::REMIX, "Remixes"),
    (Kinds::ACOUSTIC, "Acoustic"),
    (Kinds::INSTRUMENTAL, "Instrumental"),
    (Kinds::RADIO_EDIT, "Radio edits"),
    (Kinds::SPEED, "Sped up or slowed"),
    (Kinds::CHRISTMAS, "Christmas"),
    (Kinds::EXPLICIT, "Explicit"),
    (Kinds::KNOWN, "Already liked"),
];
/// The setting for them. The queue leads to it.
const SETTING: &str = "Skip these songs";
/// Height of a line of the kinds, and the space between them.
const CHIP: f32 = 32.;
const GAP: f32 = 8.;

/// What the rules are made from. They are only made again when that has changed.
#[derive(Clone, Default, PartialEq)]
struct Sign {
    uri: String,
    /// Whether the rules are for this list, and whether it is one of the listener's own.
    list: Option<bool>,
    kinds: u16,
    likes: (usize, usize),
    /// The artists on the list of those who use AI, and the ones that are spared.
    artists: (usize, usize),
}
/// What the player was told last.
#[derive(Default)]
pub struct Told {
    sign: Sign,
    /// The list that played then, which goes on for a moment when another one is started.
    before: String,
    /// The liked songs, and what they were read from.
    known: Arc<HashSet<String>>,
    known_of: (usize, usize),
}

impl Desk {
    /// The name of the setting that most likely has left something out.
    pub fn rules_setting(&self) -> &'static str {
        tr(if self.skipped_kinds().is_empty() { ai_music::SETTING } else { SETTING })
    }
    fn skipped_kinds(&self) -> Kinds {
        Kinds(self.extra.skip_kinds)
    }
    /// Whether songs of this list are passed over, and whether it is one of the listener's own. An album, the songs
    /// of an artist and what was searched for are played as they are.
    fn skips_in(&self, uri: &str) -> Option<bool> {
        let own = matches!(uri, LIKED | LIKED_SONGS_URI)
            || uri.starts_with("spotify:playlist:")
                && (self.own_lists().any(|i| i.uri == uri) || matches!(self.pages.get(&Route::item(uri)).map(AsRef::as_ref), Some(Page::List(l)) if l.owner == "You"));
        let list = own || uri.starts_with("spotify:playlist:") || uri.starts_with("spotify:station:");
        (list && (!own || self.extra.skip_own)).then_some(own)
    }
    /// Which liked songs there are, as far as that can be told without looking at each of them.
    fn likes_sign(&self) -> (usize, usize) {
        (self.likes.len(), self.pages.get(&Route::item(LIKED)).map_or(0, |p| Arc::as_ptr(p) as usize))
    }
    fn rules_sign(&self, uri: &str) -> Sign {
        let kinds = self.skipped_kinds();
        let (artists, spared) = self.ai_rules();
        if kinds.is_empty() && artists.is_empty() {
            return Sign::default();
        }
        Sign { uri: uri.into(), list: self.skips_in(uri), kinds: kinds.0, likes: if kinds.has(Kinds::KNOWN) { self.likes_sign() } else { (0, 0) }, artists: (Arc::as_ptr(&artists) as usize, Arc::as_ptr(&spared) as usize) }
    }
    fn rules_of(&mut self, sign: &Sign) -> Rules {
        let kinds = Kinds(sign.kinds);
        if kinds.has(Kinds::KNOWN) {
            if self.v.skips.known_of != sign.likes {
                self.v.skips.known = Arc::new(self.likes.clone());
                self.v.skips.known_of = sign.likes
            }
        } else if !self.v.skips.known.is_empty() {
            (self.v.skips.known, self.v.skips.known_of) = Default::default()
        }
        let (artists, spared) = self.ai_rules();
        Rules { kinds, artists, spared, known: self.v.skips.known.clone(), list: sign.list.map(|own| (sign.uri.clone(), own)) }
    }
    /// Which songs of a list are passed over. This goes through all of them.
    pub fn left_out(&mut self, uri: &str, ts: &[Track]) -> HashSet<String> {
        let sign = self.rules_sign(uri);
        if sign.list.is_none() {
            return HashSet::new();
        }
        self.rules_of(&sign).leave_of(uri, ts)
    }
    /// Tells the player the rules for a list, before it plays that.
    pub fn send_rules(&mut self, uri: &str) {
        let sign = self.rules_sign(uri);
        self.v.skips.before = self.local.context_uri.clone();
        if sign != self.v.skips.sign {
            let rules = self.rules_of(&sign);
            self.v.skips.sign = sign;
            self.player.send(PlayerCommand::SetRules(rules))
        }
    }
    /// The same whenever something that the rules go by has changed.
    pub fn follow_rules(&mut self) {
        if self.extra.skip_kinds == 0 && !self.extra.hide_ai && self.v.skips.sign == Sign::default() {
            return;
        }
        if self.skipped_kinds().has(Kinds::KNOWN) && !self.pages.contains_key(&Route::item(LIKED)) {
            self.ensure(&Route::item(LIKED))
        }
        let now = self.local.context_uri.clone();
        let told = &mut self.v.skips;
        // The player takes a moment to begin with the list it was told about.
        let uri = if now == told.sign.uri {
            told.before.clone_from(&now);
            now
        } else if now == told.before && !told.sign.uri.is_empty() {
            told.sign.uri.clone()
        } else {
            now
        };
        let sign = self.rules_sign(&uri);
        if sign != self.v.skips.sign {
            self.send_rules(&uri)
        }
    }

    /// The settings for that, below those for songs that were heard lately.
    pub fn skip_settings(&mut self, ui: &mut Ui) {
        let query = self.v.settings_query.trim().to_owned();
        let own = tr("Skip them in my playlists too");
        if !query.is_empty() {
            let words: Vec<&str> = [SETTING, "Karaoke", "Explicit", "Christmas", own].into_iter().chain(KINDS.iter().map(|k| k.1)).collect();
            if !library::settings_hit_any(&query, &words) {
                return;
            }
            library::settings_mark()
        }
        let words = KINDS.map(|k| tr(k.1));
        let widths = words.map(|s| ui.ctx.measure(s, 13.5, Weight::Semibold).x + 28.);
        let places = flow(&widths, GAP, ui.available_width() - 30.);
        let lines = 1 + places.last().map_or(0, |p| p.1);
        let a = row(ui, 46. + lines as f32 * (CHIP + GAP) + 6.);
        let theme = css::active();
        let bg = theme.surface_bg.unwrap_or_else(|| Color::white(0.044));
        ui.painter().fill(a, 13., bg.fade(theme.surface_opacity.unwrap_or(1.)));
        text(ui, sub(a, 15., 5., a.width() - 30., 38.), tr(SETTING), 15., Weight::Medium, text_color());
        for ((kind, _), (s, (w, (x, line)))) in KINDS.into_iter().zip(words.into_iter().zip(widths.into_iter().zip(places))) {
            let b = sub(a, 15. + x, 44. + line as f32 * (CHIP + GAP), w, CHIP);
            if chip_switch(ui, ("skip", kind.0), b, s, self.skipped_kinds().has(kind)) {
                let mut kinds = self.skipped_kinds();
                kinds.toggle(kind);
                self.extra.skip_kinds = kinds.0;
                self.save()
            }
        }
        let before = (ui.enabled, ui.opacity);
        let any = !self.skipped_kinds().is_empty();
        let id = ui.make_id("skip-own");
        let t = ui.ctx.animate_bool(id, any, Tuning::SNAP).clamp(0., 1.);
        (ui.enabled, ui.opacity) = (before.0 && any, before.1 * (0.7 + 0.3 * t));
        let b = library::setting_row(ui, own, 52.);
        if library::switch(ui, b, own, self.extra.skip_own) {
            self.extra.skip_own ^= true;
            self.save()
        }
        (ui.enabled, ui.opacity) = before;
        if query.is_empty() {
            let s = tr("Radio, similar songs and playlists by others pass over them. Albums and songs that you pick always play. The kind of a song is read from its title, so some may be missed.");
            ui.styled_text(s, TextStyle::new(14.).wrap(ui.available_width()), muted_color());
        }
    }
    /// Says below the songs of a list how many of them are passed over, and leads to the setting.
    pub fn queue_skipped(&mut self, ui: &mut Ui) {
        let n = self.audio.upcoming_left_out;
        let id = ui.make_id("queue-skipped");
        let t = ui.ctx.animate_bool(id, n > 0, Tuning::SNAP).clamp(0., 1.);
        if t < 0.01 {
            return;
        }
        // While it goes away it still says how many there were.
        let count = id.with("count");
        if n > 0 {
            ui.ctx.set(count, n)
        }
        let n: usize = ui.ctx.get(count);
        let b = row(ui, 30. * t);
        let before = ui.opacity;
        ui.opacity *= t;
        let s = i18n::tn("{count} song is skipped", "{count} songs are skipped", n as u64);
        let left = if css::spotify() { 8. } else { 4. };
        let a = rect(b.left() + left, b.top(), b.width() - left - 8., 26.);
        let pressed = link_text_ex(ui, "queue-skipped", a, &s, 13., Weight::Medium, MUTED).0 && t > 0.9;
        let w = ui.ctx.measure(&s, 13., Weight::Medium).x.min(a.width());
        if !self.tune_line(ui, sub(a, 0., 0., w, a.height()), pressed) && pressed {
            self.go(Route::Settings);
            self.v.settings_query = self.rules_setting().to_owned()
        }
        ui.opacity = before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_can_be_chosen_once() {
        let mut all = Kinds::default();
        for (kind, name) in KINDS {
            assert!(!all.has(kind) && !name.is_empty(), "{name}");
            all.toggle(kind)
        }
        assert_eq!(all.0, 0x1ff);
    }
}
