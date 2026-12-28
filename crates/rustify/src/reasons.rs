//! Why something happened that nobody asked for: a song that never came, another volume, music that goes on after the
//! last song. A small dot beside the player tells that there is something to know. It never opens by itself. Pressed, it
//! turns into one sentence with the button that changes it, and the last ones are listed below.
use super::*;
use rust_glass::geometry::{lerp, smoothstep};
use rust_glass::widgets::popup::{popup, popup_cover, popup_shown, PopupFrom};
use rustify_player::{Passed, Program, Refusal, Why};

const KEPT: usize = 20;
const WIDTH: f32 = 340.;
/// So long the dot waits for somebody who wants to know, in seconds. After that it is an old story.
const WAITS: u64 = 600;
/// So long the sentence stands in the place of the artists in Music.
const SAYS: f64 = 7.;
const DOT: f32 = 9.;
/// A song that is this much louder or quieter than its file, in dB, is one that somebody may wonder about.
const HEARD: f32 = 4.;
/// The same for what the equalizer needs as room.
const ROOM: f32 = 2.;

#[derive(Clone, Debug)]
pub enum What {
    /// The player has told it.
    Told(Why),
    /// The music made room for this program, and may have paused for it.
    Room(Program, bool),
    /// The sleep timer has ended the music.
    Slept,
    /// The output is not ours alone, though that was wished for.
    Refused(Refusal),
    /// All songs are equally loud, and this one was changed by so many dB for that.
    Level(f32),
    /// The equalizer has turned everything down by so many dB, to have room for what it lifts.
    Equalizer(f32),
    /// The sound is made even for these headphones.
    Headphones(String),
}
/// Whether the dot comes for it.
#[derive(Clone, Debug, PartialEq)]
enum Lights {
    Always,
    /// Once as long as the program runs, for each of these.
    Once(String),
    /// Only the very first time. It goes on like that, and is no news.
    First(u8),
    /// Something else on the screen has said it at once.
    Never,
}

#[derive(Clone, Debug)]
struct Reason {
    id: u64,
    what: What,
    /// The artist that is blocked, by address and name.
    artist: Option<(String, String)>,
    /// In seconds since 1970.
    at: u64,
}

#[derive(Default)]
pub struct Reasons {
    /// The newest last.
    all: VecDeque<Reason>,
    /// The number of the last one that the player has told.
    told: u64,
    room: Option<(String, bool)>,
    lit: HashSet<String>,
    /// The one that the dot is there for, and since when.
    waits: Option<(u64, Instant)>,
    /// The one that is shown at the top, or was the last time.
    shown: u64,
    from: Option<PopupFrom>,
    /// The dot that it opened from. Nothing for one that opened from a menu.
    by: &'static str,
    opened: f64,
    /// Since when one stands in the place of the artists, and in which player.
    says: Option<(f64, &'static str)>,
}

impl What {
    fn lights(&self, artist: Option<&str>) -> Lights {
        match self {
            Self::Told(Why::Passed { why: Passed::Blocked, .. }) => Lights::Once(format!("artist {}", artist.unwrap_or_default())),
            Self::Told(Why::Passed { why: Passed::Rules, .. }) => Lights::Once("rules".into()),
            Self::Told(Why::Passed { why: Passed::Missing, .. }) => Lights::Once("missing".into()),
            Self::Told(Why::Similar) => Lights::Once("similar".into()),
            Self::Told(Why::Volume { output, .. }) => Lights::Once(format!("volume {output}")),
            Self::Told(Why::Later) => Lights::First(1),
            Self::Told(Why::Quality(_)) => Lights::First(1 << 1),
            Self::Told(Why::WentBack) => Lights::First(1 << 2),
            Self::Level(_) => Lights::First(1 << 3),
            Self::Equalizer(_) => Lights::First(1 << 4),
            Self::Headphones(_) => Lights::First(1 << 5),
            Self::Told(Why::Gone(_)) | Self::Room(..) | Self::Refused(_) => Lights::Never,
            Self::Told(Why::Passed { why: Passed::Broken, .. } | Why::Ended | Why::WentOn(_)) | Self::Slept => Lights::Always,
        }
    }
    /// Whether `new` is about the same as this one and takes its place in the list, where it is. Those are no events
    /// but go on for a while.
    fn goes_on_as(&self, new: &Self) -> bool {
        match (self, new) {
            (Self::Level(_), Self::Level(_)) | (Self::Equalizer(_), Self::Equalizer(_)) | (Self::Told(Why::Later), Self::Told(Why::Later)) => true,
            (Self::Told(Why::Quality(a)), Self::Told(Why::Quality(b))) => a == b,
            (Self::Headphones(a), Self::Headphones(b)) => a == b,
            _ => false,
        }
    }
}

fn decibels(by: f32) -> String {
    format!("{:.0} dB", by.abs())
}
fn percent(volume: f32) -> String {
    format!("{:.0}%", volume * 100.)
}
fn clock(at: u64) -> String {
    let local = stats::local(at);
    format!("{}:{:02}", local / 3600 % 24, local / 60 % 60)
}
/// The song and how many went with it, as one sentence.
fn passed(why: Passed, song: &Track, more: usize, artist: &str) -> String {
    let name = item_title(&song.uri, &song.title);
    let count = more as u64 + 1;
    match (why, more) {
        (Passed::Blocked, 0) => tf("Skipped {song}, because you blocked {artist}", &[("song", name), ("artist", artist)]),
        (Passed::Blocked, _) => i18n::tn("Skipped {count} song, because you blocked {artist}", "Skipped {count} songs, because you blocked {artist}", count).replace("{artist}", artist),
        (Passed::Rules, 0) => tf("Skipped {song}, as you chose in the settings", &[("song", name)]),
        (Passed::Rules, _) => i18n::tn("Skipped {count} song, as you chose in the settings", "Skipped {count} songs, as you chose in the settings", count),
        (Passed::Missing, 0) if local_files::is_local_uri(&song.uri) => tf("{name} is not on this computer. It plays here once its folder is in your local files.", &[("name", name)]),
        (Passed::Missing, 0) => tf("Skipped {song}, because Spotify does not offer it here", &[("song", name)]),
        (Passed::Missing, _) => i18n::tn("Skipped {count} song that cannot be played here", "Skipped {count} songs that cannot be played here", count),
        (Passed::Broken, _) => tf("Skipped {song}, because it did not load", &[("song", name)]),
    }
}
impl Reason {
    fn sentence(&self) -> String {
        match &self.what {
            What::Told(Why::Passed { why, song, more }) => passed(*why, song, *more, self.artist.as_ref().map_or("", |a| &a.1)),
            What::Told(Why::Similar) => tr("That was the last song, so similar ones go on").into(),
            What::Told(Why::Ended) => tr("That was the last song, and similar ones are off").into(),
            What::Told(Why::Later) => tr("Songs you heard lately come later in this shuffle").into(),
            What::Told(Why::Quality(format)) => {
                let rate = ["96", "160", "320"].get(*format as usize).copied().unwrap_or_default();
                tf("Playing at {rate} kbps, because Spotify gave nothing better for this song", &[("rate", rate)])
            }
            What::Told(Why::Volume { output, now, .. }) => tf("The volume is {percent}, as it was last on {device}", &[("percent", &percent(*now)), ("device", output)]),
            What::Told(Why::WentBack) => tr("Went back a little, because the pause was long").into(),
            What::Told(Why::Gone(device)) => tf("Paused, because {device} disconnected", &[("device", device)]),
            What::Told(Why::WentOn(device)) => tf("Went on without {device}, which disconnected", &[("device", device)]),
            What::Room(p, false) => tf("Quieter, because {name} was heard", &[("name", &p.name)]),
            What::Room(p, true) => tf("Paused, because {name} was heard", &[("name", &p.name)]),
            What::Slept => tr("Paused, because the sleep timer ended").into(),
            What::Refused(no) => exclusive::why(*no).into(),
            What::Level(by) if *by < 0. => tf("Quieter by {gain}, so that all songs are equally loud", &[("gain", &decibels(*by))]),
            What::Level(by) => tf("Louder by {gain}, so that all songs are equally loud", &[("gain", &decibels(*by))]),
            What::Equalizer(by) => tf("Quieter by {gain}, because the equalizer lifts some tones", &[("gain", &decibels(*by))]),
            What::Headphones(name) => tf("The sound is corrected for {name}", &[("name", name)]),
        }
    }
}

impl Reasons {
    /// Takes a new one in. `first` are those that the dot has come for once and for all.
    fn add(&mut self, what: What, artist: Option<(String, String)>, at: u64, first: &mut u8) {
        if let Some(old) = self.all.iter_mut().find(|r| r.what.goes_on_as(&what)) {
            old.what = what;
            return;
        }
        // A program that was made room for a moment ago has only gone on.
        if let (Some(last), What::Room(new, _)) = (self.all.back_mut(), &what) {
            if matches!(&last.what, What::Room(old, _) if old.key == new.key) {
                (last.what, last.at) = (what, at);
                return;
            }
        }
        let lights = match what.lights(artist.as_ref().map(|a| a.0.as_str())) {
            Lights::Always => true,
            Lights::Never => false,
            Lights::Once(what) => self.lit.insert(what),
            Lights::First(bit) => {
                let new = *first & bit == 0;
                *first |= bit;
                new
            }
        };
        if self.all.len() == KEPT {
            self.all.pop_front();
        }
        let id = self.all.back().map_or(1, |r| r.id + 1);
        self.all.push_back(Reason { id, what, artist, at });
        if lights {
            self.waits = Some((id, Instant::now()))
        }
    }
    /// What the dot is there for, or what was shown last, or the newest.
    fn head(&self) -> Option<&Reason> {
        let id = self.waits.map_or(self.shown, |w| w.0);
        self.all.iter().find(|r| r.id == id).or(self.all.back())
    }
    /// Somebody looks at it now.
    fn read(&mut self) {
        self.shown = self.waits.take().map(|w| w.0).or(self.all.back().map(|r| r.id)).unwrap_or_default()
    }
    fn says(&self, now: f64, place: &str) -> bool {
        self.says.is_some_and(|(at, there)| there == place && now - at < SAYS)
    }
}

impl Desk {
    pub fn reasons_id() -> Id {
        Id::new("reasons")
    }
    /// Whether there is anything in the list. What plays elsewhere has its reasons there.
    pub fn has_reasons(&self) -> bool {
        !self.v.reasons.all.is_empty() && self.remote_target().is_none()
    }
    pub fn because(&mut self, what: What) {
        let artist = match &what {
            What::Told(Why::Passed { why: Passed::Blocked, song, .. }) => {
                song.artists.iter().find(|a| self.artist_blocked(&a.uri)).or(song.artists.first()).map(|a| (a.uri.clone(), a.name.clone()))
            }
            _ => None,
        };
        let before = self.extra.reasons_seen;
        self.v.reasons.add(what, artist, rustify_player::now_secs(), &mut self.extra.reasons_seen);
        if self.extra.reasons_seen != before {
            self.save()
        }
    }
    /// Gathers what has happened since the last frame.
    pub fn follow_reasons(&mut self) {
        let local = self.local.clone();
        let told = self.v.reasons.told;
        for (number, why) in local.whys.iter().filter(|w| w.0 > told) {
            self.v.reasons.told = *number;
            self.because(What::Told(why.clone()))
        }
        let same = match (&local.room, &self.v.reasons.room) {
            (Some(now), Some((key, paused))) => now.program.key == *key && now.paused == *paused,
            (now, before) => now.is_none() && before.is_none(),
        };
        if !same {
            self.v.reasons.room = local.room.as_ref().map(|r| (r.program.key.clone(), r.paused));
            if let Some(r) = &local.room {
                self.because(What::Room(r.program.clone(), r.paused))
            }
        }
        if !local.is_playing() {
            return;
        }
        if let Some(by) = local.level.filter(|by| by.abs() >= HEARD) {
            self.because(What::Level(by))
        }
        if self.extra.eq_enabled {
            let by = self.player.equalizer().preamp_db();
            // One that was set by hand is no news to whoever did that.
            if by <= -ROOM && self.extra.eq_preamp.is_none() {
                self.because(What::Equalizer(by))
            }
        }
    }

    /// The words of the button that belongs to it. `None` when there is nothing left to change.
    fn reason_button(&self, r: &Reason) -> Option<String> {
        let again = |on: bool| Some(if on { tr("Do not do this again") } else { tr("Do this again") }.to_owned());
        match &r.what {
            What::Told(Why::Passed { why: Passed::Blocked, more, .. }) => match &r.artist {
                Some((uri, _)) if *more > 0 => self.artist_blocked(uri).then(|| tr("Allow this artist").into()),
                _ => Some(tr("Play it once").into()),
            },
            What::Told(Why::Passed { why: Passed::Rules, more, .. }) => Some(if *more > 0 { tr("Open the setting") } else { tr("Play it once") }.into()),
            What::Told(Why::Passed { why: Passed::Missing, more, song }) => match () {
                _ if *more > 0 => None,
                _ if local_files::is_local_uri(&song.uri) => Some(tr("Local files").into()),
                _ => Some(tr("Look for another version").into()),
            },
            What::Told(Why::Passed { why: Passed::Broken, .. }) => Some(tr("Try again").into()),
            What::Told(Why::Similar) => again(self.local.autoplay),
            What::Told(Why::Ended) => (!self.local.autoplay).then(|| tr("Go on with similar songs").into()),
            What::Told(Why::Later) => again(!self.extra.plain_shuffle),
            What::Told(Why::Quality(_)) | What::Equalizer(_) | What::Headphones(_) => Some(tr("Open the setting").into()),
            What::Told(Why::Volume { before, .. }) => ((self.local.volume - before).abs() > 0.01).then(|| tf("Back to {percent}", &[("percent", &percent(*before))])),
            What::Told(Why::WentBack) => again(!self.extra.goes_on_exactly),
            What::Told(Why::Gone(_)) => (!self.extra.plays_on).then(|| tr("Always keep playing").into()),
            What::Told(Why::WentOn(_)) => again(self.extra.plays_on),
            What::Room(p, _) => (!self.extra.loud_for.contains_key(&p.key)).then(|| tf("Keep the music loud for {name}", &[("name", &p.name)])),
            What::Slept => (!self.local.is_on() && self.local.now_playing.is_some()).then(|| tr("Keep playing").into()),
            What::Refused(_) => Some(tr("Audio output").into()),
            What::Level(_) => again(!self.extra.no_normalize),
        }
    }
    fn open_setting(&mut self, name: &str) {
        self.v.expanded = false;
        self.show_setting(name)
    }
    /// Does what its button says. Returns whether there is nothing more to see after that.
    fn change_reason(&mut self, ctx: &mut Context, r: &Reason) -> bool {
        match &r.what {
            What::Told(Why::Passed { why: Passed::Blocked, more, .. }) if *more > 0 => {
                if let Some((uri, name)) = &r.artist {
                    self.extra.blocked_artists.retain(|u| u != uri);
                    self.player.set_blocked_artists(self.extra.blocked_artists.clone());
                    ctx.toast(Some(Icon::Info), &tf("{name} can be played again", &[("name", name)]))
                }
            }
            What::Told(Why::Passed { why: Passed::Rules, more, .. }) if *more > 0 => {
                self.open_setting(self.rules_setting());
                return true;
            }
            What::Told(Why::Passed { why: Passed::Missing, song, .. }) => {
                self.v.expanded = false;
                if local_files::is_local_uri(&song.uri) {
                    self.go(Route::Files)
                } else {
                    self.go(Route::Search(format!("{} {}", song.title, song.artists.first().map_or("", |a| &a.name))))
                }
                return true;
            }
            What::Told(Why::Passed { song, .. }) => {
                self.player.send(PlayerCommand::PlayOnce(song.as_ref().clone()));
                return true;
            }
            What::Told(Why::Similar) => self.player.set_autoplay(!self.local.autoplay),
            What::Told(Why::Ended) => {
                self.player.set_autoplay(true);
                self.player.send(PlayerCommand::Next);
                return true;
            }
            What::Told(Why::Later) => {
                self.extra.plain_shuffle ^= true;
                self.send_freshness(true)
            }
            What::Told(Why::Quality(_)) => {
                self.open_setting(tr("Streaming quality"));
                return true;
            }
            What::Told(Why::Volume { before, .. }) => self.set_volume_active(*before),
            What::Told(Why::WentBack) => self.extra.goes_on_exactly ^= true,
            What::Told(Why::Gone(_) | Why::WentOn(_)) => self.set_plays_on(!self.extra.plays_on),
            What::Room(p, _) => self.keep_loud(ctx, p.clone()),
            What::Slept => {
                self.player.send(PlayerCommand::SetPaused(false));
                return true;
            }
            What::Refused(_) => {
                self.v.expanded = false;
                self.v.pane = Pane::AudioOutput;
                return true;
            }
            What::Level(_) => {
                self.extra.no_normalize ^= true;
                self.player.normalize(self.extra.normalized());
                self.extra.tune(self.player.equalizer())
            }
            What::Equalizer(_) | What::Headphones(_) => {
                self.open_setting(tr("Equalizer"));
                return true;
            }
        }
        self.save();
        false
    }

    /// Opens the sentence and the list out of `from`, or out of the button for the menu.
    fn show_reasons(&mut self, ctx: &mut Context, from: PopupFrom, by: &'static str) {
        let r = &mut self.v.reasons;
        if !ctx.popup_open(Self::reasons_id()) {
            r.read();
            (r.from, r.by, r.opened, r.says) = (Some(from), by, ctx.time, None);
        }
        ctx.toggle_popup(Self::reasons_id())
    }
    pub fn open_reasons(&mut self, ctx: &mut Context) {
        self.show_reasons(ctx, self.v.more.into(), "")
    }

    /// The dot of the player `place`, with its middle at `at`, as long as there is something to know.
    pub fn reason_dot(&mut self, ui: &mut Ui, at: Vec2, place: &'static str) {
        let popup = Self::reasons_id();
        let r = &self.v.reasons;
        let waits = r.waits.is_some_and(|w| w.1.elapsed() < Duration::from_secs(WAITS)) && self.remote_target().is_none();
        let open = r.by == place && popup_shown(ui.ctx, popup);
        let says = r.says(ui.ctx.time, place);
        let on = waits || open || says;
        let id = ui.make_id(("reason-dot", place));
        let t = match css::skin() {
            Skin::Glass => ui.ctx.animate_bool(id, on, if on { Tuning::new(0.55, 0.5) } else { Tuning::new(0.3, 1.) }).max(0.),
            Skin::Spotify => make_room::straight(ui.ctx, id, on as u8 as f32, 0.12),
            Skin::Apple => ui.ctx.animate_bool(id, on, Tuning::new(0.8, 1.)).clamp(0., 1.),
        };
        if t < 0.01 && !on {
            return;
        }
        let mut hot = 0.;
        let drop = Rect::from_center_size(at, Vec2::splat(DOT + 2.));
        if on {
            let from = PopupFrom::Fill { rect: drop, corner: Corner::Capsule };
            let say = self.v.reasons.head().map(Reason::sentence).unwrap_or_default();
            let b = Rect::from_center_size(at, Vec2::splat(24.));
            let (r, h) = hit(ui, ("reason", place), b, &say);
            hot = h;
            if r.hovered && !open && !says {
                tooltip(ui.ctx, r.id, b, &say)
            }
            if r.clicked() {
                if css::apple() && !says && !open && self.reason_fits(ui, &say, place) {
                    self.v.reasons.read();
                    self.v.reasons.says = Some((ui.ctx.time, place))
                } else {
                    self.show_reasons(ui.ctx, from, place)
                }
            } else if open {
                self.v.reasons.from = Some(from)
            }
        }
        let opacity = ui.opacity;
        if open {
            ui.opacity *= 1. - popup_cover(ui.ctx, popup)
        }
        let round = |mid: Vec2, w: f32, h: f32| Rect::from_center_size(mid, vec2(w, h));
        let (z, color) = (DOT * (1. + 0.18 * hot), accent_color());
        match css::skin() {
            Skin::Glass => {
                // It falls to its place as a drop does, long on its way and round once it is there.
                let falls = 1. - t.min(1.);
                let mid = at - vec2(0., 7. * falls);
                let (w, h) = (z * t, z * t * (1. + 0.9 * falls));
                let mut p = ui.painter();
                p.fill(round(mid, w + 7., h + 7.), Corner::Capsule, color.fade(0.22 * t.min(1.)));
                p.fill(round(mid, w + 2.4, h + 2.4), Corner::Capsule, Color::black(0.4));
                p.fill(round(mid, w, h), Corner::Capsule, color.lerp(WHITE, 0.1));
                p.fill(round(mid - vec2(w * 0.17, h * 0.2), w * 0.36, h * 0.26), Corner::Capsule, Color::white(0.7))
            }
            Skin::Spotify => {
                let mut p = ui.painter();
                p.fill(round(at, (z + 4.) * t, (z + 4.) * t), Corner::Capsule, Color::BLACK);
                p.fill(round(at, z * t, z * t), Corner::Capsule, color)
            }
            Skin::Apple => {
                ui.opacity *= t;
                let z = z * lerp(0.7, 1., t);
                let mut p = ui.painter();
                p.fill(round(at, z + 3., z + 3.), Corner::Capsule, Color::black(0.35));
                p.fill(round(at, z, z), Corner::Capsule, color)
            }
        }
        ui.opacity = opacity
    }

    /// Whether a sentence has room in two lines of the player `place`.
    fn reason_fits(&self, ui: &mut Ui, say: &str, place: &str) -> bool {
        let Some((w, size)) = ui.ctx.try_get::<(f32, f32)>(Id::new(("reason-words", place))) else { return false };
        let style = TextStyle::new(size).weight(Weight::Medium).wrap(w);
        let (one, all) = (ui.layout_text("A", &style).size.y, ui.layout_text(say, &style).size.y);
        w > 90. && all < one * 2.5
    }
    /// In Music the sentence stands for some seconds where the artists are, and over the title as well when it is long.
    /// Returns how much of the title and of that line it needs.
    pub fn reason_line(&mut self, ui: &mut Ui, a: Rect, small: f32, line: f32, place: &'static str) -> (f32, f32) {
        if !css::apple() {
            return (0., 0.);
        }
        ui.ctx.set(Id::new(("reason-words", place)), (a.width(), small));
        let now = ui.ctx.time;
        let on = self.v.reasons.says(now, place);
        let id = Id::new(("reason-line", place));
        let t = ui.ctx.animate_bool(id, on, Tuning::new(0.7, 1.)).clamp(0., 1.);
        if t < 0.004 {
            return (0., 0.);
        }
        let Some(head) = self.v.reasons.head().cloned() else { return (0., 0.) };
        let say = head.sentence();
        let full = ui.ctx.measure(&say, small, Weight::Medium).x + 1.;
        let one = full <= a.width();
        let l = clamp(ui, &say, small, Weight::Medium, a.width(), if one { 1 } else { 2 });
        let b = if one { sub(a, 0., line + 1., full, line) } else { sub(a, 0., 0., l.size.x.max(40.), 2. * line + 1.) };
        let (gone, seen) = (smoothstep(0., 0.55, t), smoothstep(0.4, 1., t));
        let (opacity, enabled) = (ui.opacity, ui.enabled);
        ui.enabled &= on;
        ui.opacity *= seen;
        let (r, h) = hit(ui, ("reason-line", place), b, &say);
        ui.painter().text(vec2(b.left(), (b.center().y - l.size.y * 0.5).round()), &l, text_color().lerp(accent_color(), h));
        let mut over = r.hovered;
        let label = self.reason_button(&head).filter(|s| one && full + 12. + ui.ctx.measure(s, small, Weight::Semibold).x <= a.width());
        let mut done = false;
        if let Some(label) = label {
            let c = sub(a, full + 11., line + 1., a.width() - full - 11., line);
            over |= self.over(ui, c);
            done = link_text_ex(ui, ("reason-do", place), c, &label, small, Weight::Semibold, accent_color()).0
        }
        (ui.opacity, ui.enabled) = (opacity, enabled);
        if on {
            if over {
                // It does not go away from under the pointer.
                let at = self.v.reasons.says.map_or(now, |s| s.0);
                self.v.reasons.says = Some((at.max(now - SAYS + 1.5), place))
            }
            let left = SAYS - (now - self.v.reasons.says.map_or(now, |s| s.0));
            ui.ctx.request_repaint_after(Duration::from_secs_f64(left.max(0.05)))
        }
        if done {
            self.change_reason(ui.ctx, &head);
            self.v.reasons.says = None
        } else if r.clicked() {
            self.show_reasons(ui.ctx, PopupFrom::Fill { rect: b, corner: Corner::Radius(6.) }, "line")
        }
        if one { (0., gone) } else { (gone, gone) }
    }

    /// The sentence with its button, and the ones before it.
    pub fn reasons_popup(&mut self, ctx: &mut Context) {
        let id = Self::reasons_id();
        let Some(from) = self.v.reasons.from.filter(|_| popup_shown(ctx, id)) else { return };
        let r = &self.v.reasons;
        let Some(head) = r.all.iter().find(|x| x.id == r.shown).or(r.all.back()).cloned() else {
            ctx.set_popup(id, false);
            return;
        };
        let rest: Vec<Reason> = r.all.iter().rev().filter(|x| x.id != head.id).cloned().collect();
        let (since, still) = (ctx.time - r.opened, self.extra.reduce);
        let wide = WIDTH.min(ctx.screen.width() - 24.);
        let most = (ctx.screen.height() - 260.).clamp(90., 250.);
        let mut done = None;
        popup(ctx, id, from, wide, |ui| {
            let words = ui.layout_text(&head.sentence(), &TextStyle::new(15.).weight(Weight::Semibold).wrap(ui.available_width() - 20.));
            let a = row(ui, words.size.y + 14.).shrink2(vec2(10., 0.));
            ui.painter().text(vec2(a.left(), a.top() + 8.), &words, text_color());
            let a = row(ui, 38.).shrink2(vec2(10., 0.));
            if let Some(label) = self.reason_button(&head) {
                let w = button_width(ui, &label, 14., 32., 0.).min(a.width() - 52.);
                if pill(ui, "reason-do", sub(a, -2., 3., w, 32.), &label, None, true) {
                    done = Some(head.clone())
                }
            }
            ui_kit::right(ui, a, &clock(head.at), 12., Weight::Regular, muted_color());
            if rest.is_empty() {
                ui.space(4.);
                return;
            }
            let a = row(ui, 34.).shrink2(vec2(10., 0.));
            ui.painter().fill(sub(a, 0., 6., a.width(), 1.), 0., Color::white(0.1));
            text(ui, sub(a, 0., 12., a.width(), 20.), tr("Before that"), 12., Weight::Semibold, muted_color());

            let w = ui.available_width() - 20.;
            let style = TextStyle::new(13.).wrap(w);
            let all: Vec<_> = rest.iter().map(|r| (r, ui.layout_text(&r.sentence(), &style), self.reason_button(r))).collect();
            let tall: f32 = all.iter().map(|(_, l, _)| l.size.y + 32.).sum();
            let (gap, time, way) = match css::skin() {
                Skin::Glass => (0.04, 0.34, 10.),
                Skin::Spotify => (0., 0.12, 0.),
                Skin::Apple => (0.05, 0.45, 0.),
            };
            let shown = |n: usize| if still { 1. } else { (((since - 0.1) as f32 - n.min(8) as f32 * gap) / time).clamp(0., 1.) };
            if shown(all.len()) < 1. {
                ui.ctx.request_repaint()
            }
            ScrollArea::new().id("reasons").height(tall.min(most)).fade(6., 14.).show(ui, |ui| {
                ui.spacing = 0.;
                let opacity = ui.opacity;
                for (n, (r, l, label)) in all.iter().enumerate() {
                    let t = shown(n);
                    ui.opacity = opacity * t;
                    let a = row(ui, l.size.y + 32.).shrink2(vec2(10., 0.)).translate(vec2(-way * (1. - t).powi(2), 0.));
                    ui.painter().text(vec2(a.left(), a.top() + 5.), l, text_color());
                    let low = sub(a, 0., l.size.y + 6., a.width(), 20.);
                    let at = clock(r.at);
                    text(ui, low, &at, 12., Weight::Regular, muted_color());
                    if let Some(label) = label {
                        let x = ui.ctx.measure(&at, 12., Weight::Regular).x + 10.;
                        if link_text_ex(ui, ("reason", r.id), sub(low, x, 0., low.width() - x, 20.), label, 12.5, Weight::Semibold, accent_color()).0 {
                            done = Some((*r).clone())
                        }
                    }
                }
                ui.opacity = opacity
            });
            ui.space(2.)
        });
        if let Some(r) = done {
            if self.change_reason(ctx, &r) {
                ctx.set_popup(id, false)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(name: &str) -> Arc<Track> {
        Arc::new(Track { uri: format!("spotify:track:{name}"), title: name.into(), playable: true, ..Default::default() })
    }
    fn blocked(name: &str) -> What {
        What::Told(Why::Passed { why: Passed::Blocked, song: song(name), more: 0 })
    }
    fn by(artist: &str) -> Option<(String, String)> {
        Some((format!("spotify:artist:{artist}"), artist.into()))
    }
    fn program(name: &str) -> Program {
        Program { key: name.into(), name: name.into() }
    }

    #[test]
    fn the_dot_comes_once_for_the_same_reason() {
        let (mut r, mut first) = (Reasons::default(), 0);
        r.add(blocked("a"), by("Oda"), 10, &mut first);
        assert_eq!(r.waits.unwrap().0, 1);
        r.read();
        r.add(blocked("b"), by("Oda"), 20, &mut first);
        assert!(r.waits.is_none() && r.all.len() == 2, "it is in the list, and no news");
        r.add(blocked("c"), by("Teo"), 30, &mut first);
        assert_eq!(r.waits.unwrap().0, 3, "another artist");
    }
    #[test]
    fn what_goes_on_all_the_time_lights_the_dot_only_the_first_time_ever() {
        let (mut r, mut first) = (Reasons::default(), 0);
        r.add(What::Level(-6.), None, 10, &mut first);
        assert!(r.waits.is_some() && first != 0);
        let mut later = Reasons::default();
        later.add(What::Level(-6.), None, 10, &mut first);
        assert!(later.waits.is_none() && later.all.len() == 1);
        // Each song has another number, and there is still one line for all of them.
        later.add(blocked("a"), by("Oda"), 20, &mut first);
        later.add(What::Level(-9.), None, 30, &mut first);
        assert_eq!(later.all.len(), 2);
        assert!(matches!(later.all[0], Reason { what: What::Level(by), at: 10, .. } if by == -9.));
    }
    #[test]
    fn what_was_said_elsewhere_is_only_in_the_list() {
        let (mut r, mut first) = (Reasons::default(), 0);
        r.add(What::Room(program("Calls"), false), None, 10, &mut first);
        r.add(What::Room(program("Calls"), true), None, 20, &mut first);
        r.add(What::Told(Why::Gone("Earbuds".into())), None, 30, &mut first);
        r.add(What::Room(program("Video"), false), None, 40, &mut first);
        assert!(r.waits.is_none());
        assert_eq!(r.all.iter().map(|x| x.at).collect::<Vec<_>>(), [20, 30, 40], "a program that goes on is one line");
    }
    #[test]
    fn the_newest_one_does_not_hide_what_the_dot_came_for() {
        let (mut r, mut first) = (Reasons::default(), 0xff);
        r.add(blocked("a"), by("Oda"), 10, &mut first);
        r.add(What::Level(-6.), None, 11, &mut first);
        assert_eq!(r.head().unwrap().id, 1);
        r.read();
        assert_eq!(r.head().unwrap().id, 1, "also while it is read");
        r.read();
        assert_eq!(r.head().unwrap().id, 2, "from the menu it is the newest");
    }
    #[test]
    fn the_last_twenty_are_kept() {
        let (mut r, mut first) = (Reasons::default(), 0);
        for n in 0..50 {
            r.add(blocked("a"), by("Oda"), n, &mut first)
        }
        assert_eq!((r.all.len(), r.all[0].at, r.all[0].id), (20, 30, 31));
    }
    #[test]
    fn every_reason_is_a_whole_sentence() {
        let told = |w| What::Told(w);
        let passed = |why, more| told(Why::Passed { why, song: song("Harbour Glass"), more });
        let all = [
            passed(Passed::Blocked, 0), passed(Passed::Blocked, 2), passed(Passed::Rules, 0), passed(Passed::Rules, 4), passed(Passed::Missing, 0), passed(Passed::Missing, 1), passed(Passed::Broken, 0),
            told(Why::Similar), told(Why::Ended), told(Why::Later), told(Why::Quality(1)), told(Why::Volume { output: "Earbuds".into(), before: 0.2, now: 0.5 }), told(Why::WentBack),
            told(Why::Gone("Earbuds".into())), told(Why::WentOn("Earbuds".into())), What::Room(program("Calls"), false), What::Room(program("Calls"), true), What::Slept, What::Refused(Refusal::InUse),
            What::Level(-6.4), What::Level(5.), What::Equalizer(-3.), What::Headphones("HD 600".into()),
        ];
        let said: Vec<String> = all.into_iter().map(|what| Reason { id: 1, what, artist: by("Oda"), at: 0 }.sentence()).collect();
        assert!(said.iter().all(|s| s.len() > 15 && !s.contains(['{', '}'])), "{said:?}");
        assert_eq!(said.iter().collect::<HashSet<_>>().len(), said.len());
        assert_eq!(said[0], "Skipped Harbour Glass, because you blocked Oda");
        assert_eq!(said[1], "Skipped 3 songs, because you blocked Oda");
        assert_eq!(said[10], "Playing at 160 kbps, because Spotify gave nothing better for this song");
        assert_eq!(said[19], "Quieter by 6 dB, so that all songs are equally loud");
    }
}
