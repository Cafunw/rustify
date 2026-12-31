//! One file with everything that makes this copy of Rustify the listener's own, for another computer. Whoever
//! loads it chooses the parts, and can take them back.
//!
//! What goes into the file is listed here. Everything else stays: the login, the keys of other programs, the
//! names and addresses of devices, folders and files of this computer, and what was searched for. A number or
//! a switch that nobody listed goes along with the settings, as it cannot hold a secret.
use super::*;
use crate::library::{settings_hit_any, toggle_in};
use serde_json::{json, Map, Value};
use std::path::Path;

/// Grows when an older version could no longer read the file.
const FORMAT: u64 = 1;
/// Larger files are none of these, in bytes.
const MOST: u64 = 64 << 20;
const MOST_CSS: usize = 1 << 20;
/// The number of the message that takes back what was loaded. Edits count up from one.
pub const UNDO: u64 = u64::MAX - 1;
/// Height of a part in the sheet.
const PART: f32 = 42.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Settings,
    Look,
    Equalizer,
    Keys,
    Mixes,
    Library,
    Stats,
    Stars,
}
use Part::*;

impl Part {
    pub const ALL: [Self; 8] = [Settings, Look, Equalizer, Keys, Mixes, Library, Stats, Stars];
    /// Its name in the file.
    fn key(self) -> &'static str {
        match self {
            Settings => "settings",
            Look => "look",
            Equalizer => "equalizer",
            Keys => "shortcuts",
            Mixes => "mixes",
            Library => "library",
            Stats => "stats",
            Stars => "stars",
        }
    }
    fn label(self) -> &'static str {
        tr(match self {
            Settings => "Settings",
            Look => "Appearance and themes",
            Equalizer => "Equalizer",
            Keys => "Keyboard shortcuts",
            Mixes => "Mixes and song keys",
            Library => "Sort orders, blocked artists, notes, where you left off",
            Stats => "Listening stats",
            Stars => "Stars and tags",
        })
    }
    /// The fields of [`Extras`] that belong to it.
    fn fields(self) -> &'static [&'static str] {
        match self {
            Settings => &[
                "discord", "discord_source", "canvas", "reduce", "eco", "fps_limit", "no_tune", "close_behavior", "song_notes", "audio_quality",
                "download_quality", "artwork", "language", "no_connect", "skip_dj_speech", "pace", "lyric_size", "offset", "lyric_mode",
                "no_furigana", "lyric_latin", "plain_shuffle", "guests", "tuned_out", "spare_days", "skip_kinds", "skip_own", "no_places", "no_normalize", "volume_level", "loud_for", "skip_quiet",
            ],
            Look => &[
                "skin", "appearance", "icon", "compact", "library_view", "library_width", "folded", "side_order", "side_hidden", "song_columns",
                "columns", "artists_width", "spotify_panel", "side_width", "zoom", "plain", "custom_css", "shapes", "theme_colors",
                "theme_background", "palettes", "glass", "record_grid", "beat", "visual", "theme_settings", "glasses",
            ],
            Equalizer => &["eq_enabled", "eq_gains", "eq_preset", "eq_pro", "eq_detail", "eq_preamp", "eq_no_spectrum", "eq_effect", "eq_crossfeed", "eq_balance", "eq_headphones", "eq_saved", "eq_name"],
            Keys => &["no_keys", "shortcuts", "hotkeys"],
            Mixes => &["mixes", "transpose", "paces", "mix_effects", "marks", "global_mix"],
            Library => &["library_sort", "album_order", "playlist_order", "record_order", "playlist_sort", "show_sort", "heard", "blocked_artists", "ai_allowed", "places", "filters", "smart", "goals", "row_notes", "prompts"],
            Stats | Stars => &[],
        }
    }
    /// Whether a field goes with it, also one that came after this list.
    fn has(self, field: &str, value: &Value) -> bool {
        self.fields().contains(&field)
            || self == Settings && (value.is_boolean() || value.is_number()) && !STAYS.contains(&field) && !Self::ALL.iter().any(|p| p.fields().contains(&field))
    }
}
/// What stays on this computer: who the listener is and what was played, where things are here, and what lets
/// others in or sends something to them.
const STAYS: [&str; 35] = [
    "window_size", "window_pos", "canvas_migrated", "last_volume", "output_volumes", "history", "played", "discord_migrated", "side_open", "device_names", "output", "exclusive_outputs", "quality_split", "control", "control_port",
    "dj_access", "connect_id", "local_recent", "search_history_v2", "hidden_recent", "eq_devices", "eq_sink", "eq_ears", "playlist_covers", "download_dir", "custom", "pre_saved",
    "listenbrainz", "lastfm", "cast_used", "translate", "desk_lyrics_place", "next_card_place", "own_player_place", "town",
];
/// The same for the settings of the player, all of which are among the settings.
const PLAYER: [&str; 3] = ["auto_advance", "autoplay", "audio_cache_limit_mb"];

/// Whether a name or an address means something elsewhere too, and is no file of this computer.
fn travels(text: &str) -> bool {
    !text.split_whitespace().any(|w| local_files::is_playable_local(w))
}
/// Takes out what belongs to files of this computer.
fn scrub(v: &mut Value) {
    match v {
        Value::Object(all) => {
            all.retain(|k, v| travels(k) && v.as_str().is_none_or(travels));
            all.values_mut().for_each(scrub)
        }
        Value::Array(all) => {
            // Half an entry is worth nothing.
            let whole = |v: &Value| v.as_object().is_none_or(|o| o.values().filter_map(Value::as_str).all(travels));
            all.retain(|v| v.as_str().is_none_or(travels) && whole(v));
            all.iter_mut().for_each(scrub)
        }
        _ => (),
    }
}
fn fields_of(extra: &Extras) -> Map<String, Value> {
    match serde_json::to_value(extra) {
        Ok(Value::Object(all)) => all,
        _ => Map::new(),
    }
}
/// The settings by their parts, with everything of this computer.
fn split(extra: &Extras, prefs: &user_data::Preferences) -> Map<String, Value> {
    let all = fields_of(extra);
    let mut out = Map::new();
    for part in Part::ALL.into_iter().filter(|p| !matches!(p, Stats | Stars)) {
        out.insert(part.key().into(), all.iter().filter(|(k, v)| part.has(k, v)).map(|(k, v)| (k.clone(), v.clone())).collect());
    }
    let player = serde_json::to_value(prefs).unwrap_or_default();
    out[Settings.key()]["player"] = PLAYER.iter().map(|k| ((*k).to_owned(), player[k].clone())).collect();
    out
}
/// The settings as they go into the file.
fn pack(extra: &Extras, prefs: &user_data::Preferences) -> Map<String, Value> {
    let mut out = split(extra, prefs);
    out.values_mut().for_each(scrub);
    out
}
/// Puts back what never goes into a file: what the listener has set for the files of this computer is not what
/// another one knows better.
fn keep_own(file: &mut Value, mine: &Value) {
    match (file, mine) {
        (Value::Object(file), Value::Object(mine)) => {
            for (k, v) in mine {
                match file.get_mut(k) {
                    Some(theirs) => keep_own(theirs, v),
                    None if !travels(k) || v.as_str().is_some_and(|v| !travels(v)) => _ = file.insert(k.clone(), v.clone()),
                    None => {}
                }
            }
        }
        (Value::Array(file), Value::Array(mine)) => {
            let own = |v: &&Value| v.as_str().is_some_and(|v| !travels(v)) || v.as_object().is_some_and(|o| !o.values().filter_map(Value::as_str).all(travels));
            let mut all: Vec<_> = mine.iter().filter(own).cloned().collect();
            file.retain(|v| !all.contains(v));
            all.append(file);
            *file = all
        }
        _ => {}
    }
}
/// Up to 0.2.1 all themes had one color theme and one set of colors, and such files are around.
fn by_theme(file: &mut Map<String, Value>) {
    let Some(look) = file.get_mut(Look.key()).and_then(Value::as_object_mut) else { return };
    let skin = look.get("skin").and_then(|s| serde_json::from_value(s.clone()).ok()).unwrap_or_default();
    if let Some(Value::String(id)) = look.remove("theme").filter(|id| id != "") {
        look.entry("theme_colors").or_insert_with(|| json!({ themes::official(skin): id }));
    }
    if let Some(Value::Object(colors)) = look.remove("colors").filter(|c| c.as_object().is_some_and(|c| !c.is_empty())) {
        look.entry("palettes").or_insert_with(|| json!({ themes::official(Skin::Spotify): colors }));
    }
}
/// Puts the fields of these parts into the settings. What this version does not understand is left out.
fn unpack(extra: &mut Extras, prefs: &mut user_data::Preferences, parts: &[Part], file: &Map<String, Value>) {
    let mut all = fields_of(extra);
    let mut new = Vec::new();
    for part in parts {
        let fields = file.get(part.key()).and_then(Value::as_object).into_iter().flatten();
        // The file may come from anybody, so only what belongs into this part is taken.
        // Some are only read, and [`themes::convert`] puts them where they belong now.
        let known = |k: &String| all.contains_key(k) || part.fields().contains(&k.as_str());
        new.extend(fields.filter(|(k, v)| known(k) && part.has(k, v)).map(|(k, v)| (k.clone(), v.clone())));
    }
    // Through text, as the settings are read at the start. Reading them straight from the fields would put a second
    // copy of all that code into the program, a megabyte for something that is done once in a year.
    let read = |all: &Map<String, Value>| serde_json::from_slice::<Extras>(&serde_json::to_vec(all).ok()?).ok();
    let old = all.clone();
    all.extend(new.iter().cloned());
    if let Some(e) = read(&all) {
        *extra = e
    } else {
        all = old;
        for (k, v) in new {
            let before = all.insert(k.clone(), v);
            match (read(&all), before) {
                (Some(e), _) => *extra = e,
                (None, Some(before)) => _ = all.insert(k, before),
                (None, None) => _ = all.remove(&k),
            }
        }
    }
    if parts.contains(&Settings) {
        let player = &file.get(Settings.key()).unwrap_or(&Value::Null)["player"];
        let on = |key: &str, now: bool| player[key].as_bool().unwrap_or(now);
        prefs.auto_advance = on("auto_advance", prefs.auto_advance);
        prefs.autoplay = on("autoplay", prefs.autoplay);
        prefs.audio_cache_limit_mb = player["audio_cache_limit_mb"].as_u64().unwrap_or(prefs.audio_cache_limit_mb).clamp(64, 16384);
    }
    // A file of an older version has some of it where that version kept it, as its settings do.
    columns::convert(extra);
    themes::convert(extra);
    tidy(extra)
}
/// Numbers in a file that somebody wrote by hand are not always in their places.
fn tidy(e: &mut Extras) {
    let width = |w: f32| if w.is_finite() { w.clamp(0., 2000.) } else { 0. };
    e.lyric_size = e.lyric_size.min(2);
    e.offset = e.offset.clamp(-5000, 5000);
    e.places.truncate(places::KEPT);
    e.spare_days = e.spare_days.min(365);
    e.zoom = e.zoom.clamp(-ZOOM_STEPS, ZOOM_STEPS);
    (e.library_width, e.side_width, e.artists_width) = (width(e.library_width), width(e.side_width), width(e.artists_width));
    e.song_columns.iter_mut().flatten().for_each(|c| *c = if c.is_finite() { c.clamp(0., 1.) } else { 0. });
    e.pace = e.pace.filter(|p| p.is_finite()).map(|p| p.clamp(0.5, 3.));
    for sizes in e.shapes.values_mut() {
        sizes.retain(|name, v| match css::SIZES.iter().find(|s| s.0 == name) {
            Some(s) if v.is_finite() => {
                *v = v.clamp(s.2, s.3);
                true
            }
            _ => false,
        })
    }
    // It becomes the name of a file.
    e.theme_colors.retain(|_, id| themes::is_id(id));
    e.validate_eq()
}

impl Extras {
    /// The player hears of the switches that are about it, at the start and when they come out of a file.
    pub fn tell(&self, player: &Player) {
        player.send(PlayerCommand::GoOnElsewhere(self.plays_on));
        player.send(make_room::command(self));
        player.send(awake::watch(self));
        player.send(PlayerCommand::SkipDjSpeech(self.skip_dj_speech));
        player.send(PlayerCommand::SetPace(self.pace.unwrap_or(1.)));
        player.send(PlayerCommand::SkipQuiet(self.skip_quiet));
        player.normalize(self.normalized())
    }
}

/// What a file has, and which of it is wanted.
#[derive(Clone)]
pub struct Found {
    file: Arc<Map<String, Value>>,
    pub parts: Vec<(Part, bool)>,
}
impl Found {
    pub fn read(at: &Path) -> Result<Self, &'static str> {
        const NONE: &str = "There are no Rustify settings in this file";
        let meta = std::fs::metadata(at).map_err(|_| NONE)?;
        if !meta.is_file() || meta.len() > MOST {
            return Err(NONE);
        }
        Self::parse(&std::fs::read(at).map_err(|_| NONE)?).map_err(|new| if new { "This file is from a newer version of Rustify" } else { NONE })
    }
    /// An error says whether the file is too new.
    fn parse(bytes: &[u8]) -> Result<Self, bool> {
        let Ok(Value::Object(mut file)) = serde_json::from_slice(bytes) else { return Err(false) };
        match file.get("rustify").and_then(Value::as_u64) {
            Some(1..=FORMAT) => {}
            Some(n) if n > FORMAT => return Err(true),
            _ => return Err(false),
        }
        by_theme(&mut file);
        let there = |p: &Part| file.get(p.key()).is_some_and(|v| v.as_object().is_some_and(|o| !o.is_empty()) || v.as_array().is_some_and(|a| !a.is_empty()));
        let parts: Vec<_> = Part::ALL.into_iter().filter(there).map(|p| (p, true)).collect();
        if parts.is_empty() { Err(false) } else { Ok(Self { file: Arc::new(file), parts }) }
    }
    pub fn any(&self) -> bool {
        self.parts.iter().any(|p| p.1)
    }
    /// The height of the sheet around it, without its heading and its buttons.
    pub fn tall(&self) -> f32 {
        self.parts.len() as f32 * PART
    }
    /// A switch for each part.
    pub fn choose(&mut self, ui: &mut Ui) {
        ui.space(4.);
        let spacing = std::mem::take(&mut ui.spacing);
        for (part, on) in &mut self.parts {
            let a = row(ui, PART);
            let label = part.label();
            let l = clamp(ui, label, 14.5, Weight::Medium, a.width() - 64., 2);
            ui.painter().text(vec2(a.left(), (a.center().y - l.size.y * 0.5).round()), &l, WHITE);
            *on ^= toggle_in(ui, sub(a, a.width() - 52., 4., 52., PART), label, *on)
        }
        ui.spacing = spacing
    }
}

/// What the work with the files leads to.
pub enum News {
    Saved(Option<String>),
    Found(Result<Found, &'static str>),
    Written(Box<(Found, Written)>),
    TakenBack,
}
/// What was changed in the files, to be taken back.
#[derive(Default)]
pub struct Written {
    /// The style sheet as it was, if there was one.
    css: Option<Option<Vec<u8>>>,
    /// Color themes that were not there before, and new names of those that had to give way.
    themes: Vec<String>,
    renamed: HashMap<String, String>,
    stats: Vec<stats::Mark>,
    /// The file with the stars as it was.
    stars: Option<Vec<u8>>,
    /// Something could not be written.
    failed: bool,
}
/// The settings before something was loaded.
pub struct Before {
    parts: Vec<Part>,
    fields: Map<String, Value>,
    written: Written,
}
#[derive(Default)]
pub struct Backup {
    busy: bool,
    before: Option<Box<Before>>,
    /// What comes back once the files are as they were.
    back: Option<(Vec<Part>, Map<String, Value>)>,
}

/// Everything in one file. This reads other files, so it is no work for the thread that draws.
fn whole(mut fields: Map<String, Value>, css: &Path, [stats, stars]: [Option<&Path>; 2]) -> Value {
    let look = &mut fields[Look.key()];
    if let Some(css) = std::fs::read_to_string(css).ok().filter(|c| c.len() <= MOST_CSS && !c.trim().is_empty()) {
        look["css"] = css.into()
    }
    look["themes"] = themes::own().into_iter().map(|(id, css)| (id, Value::String(css))).collect();
    if let Some(all) = stats.map(stats::for_others).filter(|a| !a.is_empty()) {
        fields.insert(Stats.key().into(), json!(all));
    }
    if let Some(all) = stars.map(stars::for_others).filter(|a| !a.is_empty()) {
        fields.insert(Stars.key().into(), json!(all));
    }
    fields.insert("rustify".into(), FORMAT.into());
    fields.insert("version".into(), updater::CURRENT_VERSION.into());
    Value::Object(fields)
}
/// A name that is free in the folder.
fn free_name(dir: &Path, day: i64) -> PathBuf {
    let (y, m, d) = civil_from_days(day);
    let name = format!("Rustify settings {y}-{m:02}-{d:02}");
    let mut names = std::iter::once(format!("{name}.json")).chain((2..).map(|n| format!("{name} ({n}).json"))).map(|n| dir.join(n));
    names.find(|at| !at.exists()).unwrap_or_default()
}
/// Writes the parts that are files of their own.
fn write_files(found: &Found, css_at: &Path, [stats_at, stars_at]: [Option<&Path>; 2]) -> Written {
    let mut done = Written::default();
    let on = |part: Part| found.parts.contains(&(part, true));
    let look = found.file.get(Look.key()).filter(|_| on(Look)).unwrap_or(&Value::Null);
    if let Some(css) = look["css"].as_str().filter(|c| c.len() <= MOST_CSS) {
        let old = std::fs::read(css_at).ok();
        if old.as_deref() != Some(css.as_bytes()) {
            match user_data::write_settings(css_at, css.as_bytes()) {
                Ok(()) => done.css = Some(old),
                Err(_) => done.failed = true,
            }
        }
    }
    for (id, css) in look["themes"].as_object().into_iter().flatten().filter_map(|(id, css)| Some((id, css.as_str()?))) {
        match themes::bring(id, css) {
            Ok(None) => {}
            Ok(Some(name)) => {
                if name != *id {
                    done.renamed.insert(id.clone(), name.clone());
                }
                done.themes.push(name)
            }
            Err(()) => done.failed = true,
        }
    }
    if let (Some(at), Some(Value::Array(all))) = (stats_at, found.file.get(Stats.key()).filter(|_| on(Stats))) {
        let all = all.iter().filter_map(|p| serde_json::from_value(p.clone()).ok()).collect();
        match stats::merge(at, all) {
            Ok(new) => done.stats = new,
            Err(_) => done.failed = true,
        }
    }
    if let (Some(at), Some(Value::Array(all))) = (stars_at, found.file.get(Stars.key()).filter(|_| on(Stars))) {
        let all = all.iter().filter_map(|p| serde_json::from_value(p.clone()).ok()).collect();
        match stars::merge(at, all) {
            Ok(old) => done.stars = Some(old),
            Err(_) => done.failed = true,
        }
    }
    done
}
fn take_back_files(done: Written, css_at: &Path, [stats_at, stars_at]: [Option<&Path>; 2]) {
    match done.css {
        Some(Some(old)) => _ = user_data::write_settings(css_at, &old),
        Some(None) => _ = std::fs::remove_file(css_at),
        None => {}
    }
    done.themes.iter().for_each(|id| themes::take_back(id));
    if let Some(at) = stats_at {
        stats::unmerge(at, done.stats)
    }
    if let (Some(at), Some(old)) = (stars_at, done.stars) {
        stars::unmerge(at, &old)
    }
}

const GROUP: &str = "Move to another computer";

impl Desk {
    pub fn backup_settings(&mut self, ui: &mut Ui, q: &str) {
        if !settings_hit_any(q, &[GROUP, "Save to a file", "Load from a file", "backup", "import", "export"]) {
            return;
        }
        if !q.is_empty() {
            library::settings_mark()
        }
        para(ui, tr("One file with your settings, themes, equalizer, shortcuts, mixes, listening stats, stars and tags. Your login, keys and folders stay here."));
        ui.space(4.);
        let mut all = vec![(tr("Save to a file"), Icon::Download), (tr("Load from a file"), Icon::Folder)];
        if self.v.backup.before.is_some() {
            all.push((tr("Undo"), Icon::Undo))
        }
        // The look cannot change below a transition that is being edited.
        let free = !self.v.backup.busy && !self.editing_mix();
        let mut pressed = None;
        ui.add_enabled(free, |ui| {
            pressed = api::buttons(ui, &all);
            false
        });
        let j = self.jobs.clone();
        match pressed {
            Some(2) => self.take_back(),
            Some(n) if self.can_pick(ui.ctx) => {
                tokio::task::spawn_blocking(move || {
                    let picked = if n == 0 { native::pick_folder() } else { native::pick_settings() };
                    if let Some(at) = picked {
                        j.send(if n == 0 { Event::BackupTo(at) } else { Event::Backup(News::Found(Found::read(Path::new(&at)))) })
                    }
                });
            }
            _ => {}
        }
    }
    /// Writes everything into a file in this folder.
    pub fn save_backup(&mut self, folder: String) {
        if std::mem::replace(&mut self.v.backup.busy, true) {
            return;
        }
        let (fields, stats, stars, j) = (pack(&self.extra, &self.prefs), self.v.meter.file.clone(), self.v.stars.file.clone(), self.jobs.clone());
        tokio::task::spawn_blocking(move || {
            let at = free_name(Path::new(&folder), stats::day_of(session::now_ms() / 1000));
            let text = serde_json::to_vec_pretty(&whole(fields, &css::default_css_path(), [stats.as_deref(), stars.as_deref()]));
            let done = text.ok().and_then(|t| std::fs::write(&at, t).ok());
            j.send(Event::Backup(News::Saved(done.and_then(|()| Some(at.file_name()?.to_string_lossy().into_owned())))))
        });
    }
    /// Loads the parts that were chosen. Their files come first, and the settings when those are there.
    pub fn load_backup(&mut self, found: Found) {
        if std::mem::replace(&mut self.v.backup.busy, true) {
            return;
        }
        let (stats, stars, j) = (self.v.meter.file.clone(), self.v.stars.file.clone(), self.jobs.clone());
        tokio::task::spawn_blocking(move || {
            let done = write_files(&found, &css::default_css_path(), [stats.as_deref(), stars.as_deref()]);
            j.send(Event::Backup(News::Written(Box::new((found, done)))))
        });
    }
    /// Puts everything back as it was before.
    pub fn take_back(&mut self) {
        let Some(before) = self.v.backup.before.take() else { return };
        self.v.backup.busy = true;
        let (stats, stars, j) = (self.v.meter.file.clone(), self.v.stars.file.clone(), self.jobs.clone());
        let Before { parts, fields, written } = *before;
        self.v.backup.back = Some((parts, fields));
        tokio::task::spawn_blocking(move || {
            take_back_files(written, &css::default_css_path(), [stats.as_deref(), stars.as_deref()]);
            j.send(Event::Backup(News::TakenBack))
        });
    }
    pub fn backup_news(&mut self, ctx: &mut Context, news: News) {
        self.v.backup.busy = false;
        match news {
            News::Saved(Some(name)) => ctx.toast(Some(Icon::Check), &tf("Saved as “{name}”", &[("name", &name)])),
            News::Saved(None) => ctx.toast(Some(Icon::Warning), tr("Couldn’t write to this folder")),
            News::Found(Err(why)) => ctx.toast(Some(Icon::Warning), tr(why)),
            News::Found(Ok(found)) => self.popup(ctx, menus::Menu::Import(Box::new(found))),
            News::Written(done) => {
                let (found, written) = *done;
                let parts: Vec<_> = found.parts.iter().filter(|p| p.1).map(|p| p.0).collect();
                let mut file = (*found.file).clone();
                // A color theme whose name was taken has another one here.
                let chosen = file.get_mut(Look.key()).and_then(|l| l.get_mut("theme_colors")?.as_object_mut());
                for id in chosen.into_iter().flat_map(|c| c.values_mut()) {
                    if let Some(name) = id.as_str().and_then(|id| written.renamed.get(id)) {
                        *id = name.clone().into()
                    }
                }
                let fields = split(&self.extra, &self.prefs);
                for part in &parts {
                    if let (Some(theirs), Some(mine)) = (file.get_mut(part.key()), fields.get(part.key())) {
                        keep_own(theirs, mine)
                    }
                }
                self.settle(ctx, &parts, &file);
                let failed = written.failed;
                self.v.backup.before = Some(Box::new(Before { parts, fields, written }));
                if failed {
                    ctx.toast(Some(Icon::Warning), tr("Some of it couldn’t be written"))
                } else {
                    ctx.toast_action(Some(Icon::Check), tr("Settings loaded"), tr("Undo"), UNDO)
                }
            }
            News::TakenBack => {
                if let Some((parts, fields)) = self.v.backup.back.take() {
                    self.settle(ctx, &parts, &fields);
                    ctx.close_toast(UNDO);
                    ctx.toast(Some(Icon::Undo), tr("Your settings are back"))
                }
            }
        }
    }
    /// Takes over the settings of these parts, and has everybody hear of it who keeps some of them.
    fn settle(&mut self, ctx: &mut Context, parts: &[Part], file: &Map<String, Value>) {
        let (quality, alone) = (self.extra.audio_quality, self.extra.no_connect);
        let shared = (self.extra.discord, self.extra.discord_source);
        unpack(&mut self.extra, &mut self.prefs, parts, file);
        let e = &self.extra;
        for part in parts {
            match part {
                Settings => {
                    let language = e.language.unwrap_or_default();
                    if language != i18n::current() {
                        i18n::set(language);
                        self.v.lang_at = ctx.time.max(0.001);
                    }
                    session::tell_player(&self.player, e, &self.prefs);
                    if e.audio_quality != quality {
                        rustify_core::spclient::set_audio_quality(e.audio_quality);
                        self.player.reload_audio()
                    }
                }
                Look => {
                    icons::set(e.icon);
                    css::set_colors(e.palette().copied().unwrap_or_default());
                    css::set_backdrop(e.theme_choice("background") == "From the theme", false)
                }
                Equalizer => e.tune(self.player.equalizer()),
                Mixes => {
                    self.player.set_transpose(e.transpose.clone());
                    self.player.set_paces(e.paces.clone());
                    self.player.send(PlayerCommand::SetMarks(e.marks.clone()))
                }
                Library => {
                    *self.jobs.show_sort.lock().unwrap_or_else(|e| e.into_inner()) = e.show_sort.clone();
                    self.player.set_blocked_artists(e.blocked_artists.clone())
                }
                Stats => self.v.meter.grew(),
                Stars => self.v.stars.reread(),
                // They are looked at before every frame.
                Keys => {}
            }
        }
        if parts.contains(&Stats) {
            self.forget_heard();
            self.past_changed();
            self.read_heard()
        }
        if parts.contains(&Settings) {
            if self.extra.no_connect != alone {
                self.sync_devices(alone)
            }
            if (self.extra.discord, self.extra.discord_source) != shared {
                self.discord_changed()
            }
            self.put_past_on_home();
            self.send_freshness(true);
            self.set_artwork(ctx, self.extra.artwork)
        }
        if parts.contains(&Look) {
            self.show_skin(ctx, self.extra.skin.unwrap_or_default());
            self.dress(ctx);
        }
        self.save();
        ctx.request_repaint()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_counted_elsewhere_is_added_once() {
        let dir = std::env::temp_dir().join(format!("rustify-merge-{}", uuid::Uuid::new_v4().simple()));
        let at = dir.join("listening.jsonl");
        let piece = |at: u64, uri: &str| stats::Piece { at, uri: uri.into(), ms: 5000, art: "C:/covers/a.jpg".into(), ..Default::default() };
        let new = || vec![piece(1, "spotify:track:a"), piece(2, "spotify:track:a"), piece(3, "file:///mine.mp3")];
        assert_eq!(stats::merge(&at, new()).unwrap().len(), 2);
        assert!(stats::merge(&at, new()).unwrap().is_empty());
        // A crash cut the last line off.
        let mut text = std::fs::read(&at).unwrap();
        text.extend(b"{\"at\":9");
        std::fs::write(&at, &text).unwrap();
        let added = stats::merge(&at, vec![piece(4, "spotify:track:b"), piece(1, "spotify:track:a")]).unwrap();
        assert_eq!(added, [(4, "spotify:track:b".to_owned(), 5000)]);
        let all = stats::for_others(&at);
        assert!(all.len() == 3 && all.iter().all(|p| p.art.is_empty()), "covers of this computer stay here");
        stats::unmerge(&at, added);
        assert_eq!(stats::for_others(&at).iter().map(|p| p.at).collect::<Vec<_>>(), [1, 2]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn full() -> (Extras, user_data::Preferences) {
        let mut e = Extras { lyric_size: 2, zoom: 1, offset: 300, skin: Some(Skin::Spotify), ..Default::default() };
        e.set_color_theme(Some("night-sky"));
        // Everything that is nobody else's business.
        e.connect_id = "SECRET-connect".into();
        e.output = Some("SECRET-output".into());
        e.device_names.insert("SECRET-device".into(), "SECRET-name".into());
        e.switch_eq_output(Some("SECRET-other".into()));
        assert_eq!(e.eq_devices.len(), 1);
        e.history = vec!["SECRET-search".into()];
        e.hidden_recent = vec!["SECRET-hidden".into()];
        e.download_dir = Some("C:/Users/SECRET/Music".into());
        e.playlist_covers.insert("spotify:playlist:a".into(), "C:/SECRET/cover.jpg".into());
        (e.control, e.control_port, e.dj_access) = (true, 4711, Some(true));
        e.transpose.songs.insert("spotify:track:a".into(), 2);
        e.transpose.songs.insert("spotify:local:SECRET".into(), 3);
        e.mixes.entry("spotify:playlist:a".into()).or_default().on = true;
        e.mixes.entry("file:///SECRET".into()).or_default().on = true;
        e.blocked_artists = vec!["spotify:artist:x".into()];
        let place = |song: &str| places::Place { list: "spotify:playlist:a".into(), song: song.into(), ..Default::default() };
        e.places = vec![place("spotify:track:a"), place("spotify:local:SECRET")];
        e.eq_gains[0] = 4.;
        e.hotkeys = true;
        let p = user_data::Preferences {
            autoplay: false,
            last_account: "SECRET-account".into(),
            last_track_uri: "SECRET-track".into(),
            local_folders: vec!["C:/SECRET".into()],
            local_files: vec!["C:/SECRET.mp3".into()],
            ..Default::default()
        };
        (e, p)
    }

    #[test]
    fn the_file_has_nothing_private() {
        let (e, p) = full();
        let fields = pack(&e, &p);
        let text = serde_json::to_string(&fields).unwrap();
        assert!(!text.contains("SECRET") && !text.contains("4711"), "{text}");
        for key in ["control", "control_port", "dj_access", "connect_id", "output", "volume"] {
            assert!(!text.contains(&format!("\"{key}\":")), "{key}");
        }
        assert!(text.contains("spotify:track:a") && text.contains("night-sky"));
        // No field is in two parts, and none that stays is in one.
        let listed: Vec<_> = Part::ALL.iter().flat_map(|p| p.fields()).copied().chain(STAYS).collect();
        assert_eq!(listed.iter().collect::<HashSet<_>>().len(), listed.len());
        // Whatever is no switch and no number has to be in one of them, or nobody gets it back.
        let forgotten: Vec<_> = fields_of(&Extras::default()).into_iter().filter(|(k, v)| !v.is_boolean() && !v.is_number() && !listed.contains(&k.as_str())).map(|f| f.0).collect();
        assert!(forgotten.is_empty(), "{forgotten:?}");
        // Text and lists that nobody has listed stay here.
        assert!(!Settings.has("new_token", &json!("a")) && !Settings.has("new_list", &json!(["a"])) && Settings.has("new_switch", &json!(true)));
        assert!(!Settings.has("translate", &json!(true)), "nobody else decides who gets the lyrics");
        assert!(!Settings.has("control", &json!(true)) && !Settings.has("zoom", &json!(1)) && Look.has("zoom", &json!(1)));
    }
    #[test]
    fn only_the_chosen_parts_come_back() {
        let (e, p) = full();
        let bytes = serde_json::to_vec(&whole(pack(&e, &p), Path::new("no such file"), [None; 2])).unwrap();
        let found = Found::parse(&bytes).ok().unwrap();
        assert_eq!(found.parts.len(), 6, "all but the numbers, which are not there");
        let (mut mine, mut prefs) = (Extras { lyric_size: 1, connect_id: "mine".into(), output: Some("mine".into()), ..Default::default() }, user_data::Preferences::default());
        let before = pack(&mine, &prefs);
        unpack(&mut mine, &mut prefs, &[Settings, Equalizer], &found.file);
        assert_eq!((mine.lyric_size, mine.offset, mine.eq_gains[0], prefs.autoplay), (2, 300, 4., false));
        assert_eq!((mine.zoom, mine.skin, mine.hotkeys, mine.blocked_artists.len()), (0, None, false, 0));
        assert_eq!((mine.connect_id.as_str(), mine.output.as_deref(), mine.control), ("mine", Some("mine"), false));
        unpack(&mut mine, &mut prefs, &Part::ALL, &found.file);
        assert_eq!((mine.zoom, mine.skin, mine.hotkeys), (1, Some(Skin::Spotify), true));
        assert_eq!((mine.transpose.songs.len(), mine.mixes.len(), mine.places.len()), (1, 1, 1));
        unpack(&mut mine, &mut prefs, &Part::ALL, &before);
        assert_eq!(pack(&mine, &prefs), before, "as it was");
    }
    #[test]
    fn colors_of_older_files_go_to_their_theme() {
        let text = r#"{"rustify": 1, "look": {"skin": "Apple", "theme": "nord", "colors": {"accent": 3516772}, "theme_background": true}}"#;
        let found = Found::parse(text.as_bytes()).ok().unwrap();
        let (mut e, mut p) = (Extras::default(), user_data::Preferences::default());
        unpack(&mut e, &mut p, &Part::ALL, &found.file);
        assert_eq!((e.skin, e.color_theme(), e.theme_colors.len()), (Some(Skin::Apple), Some("nord"), 1));
        assert_eq!(e.palettes.iter().map(|p| (p.0.as_str(), p.1.accent)).collect::<Vec<_>>(), [("spotify", Some(3516772))]);
        e.skin = Some(Skin::Glass);
        assert_eq!(e.theme_choice("background"), "From the theme", "without a start in between");
    }
    #[test]
    fn files_of_this_computer_keep_their_settings() {
        let (e, p) = full();
        let bytes = serde_json::to_vec(&whole(pack(&e, &p), Path::new("no such file"), [None; 2])).unwrap();
        let mut file = (*Found::parse(&bytes).ok().unwrap().file).clone();
        let mut mine = Extras::default();
        let mut prefs = user_data::Preferences::default();
        mine.transpose.songs.insert("spotify:local:mine".into(), 5);
        mine.transpose.songs.insert("spotify:track:mine".into(), 5);
        mine.mixes.entry("file:///mine".into()).or_default().on = true;
        let place = |song: &str| places::Place { list: "spotify:playlist:a".into(), song: song.into(), ..Default::default() };
        mine.places = vec![place("spotify:track:mine"), place("spotify:local:mine")];
        let before = split(&mine, &prefs);
        for (part, theirs) in file.iter_mut() {
            before.get(part).into_iter().for_each(|mine| keep_own(theirs, mine))
        }
        unpack(&mut mine, &mut prefs, &Part::ALL, &file);
        let (songs, places) = (&mine.transpose.songs, mine.places.iter().map(|p| p.song.as_str()).collect::<Vec<_>>());
        assert_eq!((songs.get("spotify:local:mine"), songs.get("spotify:track:a"), songs.len()), (Some(&5), Some(&2), 2));
        assert_eq!(places, ["spotify:local:mine", "spotify:track:a"]);
        assert!(mine.mixes["file:///mine"].on && mine.mixes.len() == 2);
        // And all of it is there again as soon as that is taken back.
        unpack(&mut mine, &mut prefs, &Part::ALL, &before);
        assert_eq!(split(&mine, &prefs), before);
        assert_eq!((mine.transpose.songs.len(), mine.places.len(), mine.mixes.len()), (2, 2, 1));
    }
    #[test]
    fn a_strange_file_does_no_harm() {
        for (text, new) in [("", false), ("[]", false), ("{}", false), (r#"{"rustify": 0, "settings": {"zoom": 1}}"#, false), (r#"{"rustify": 1}"#, false), (r#"{"rustify": 2, "settings": {"eco": true}}"#, true)] {
            assert_eq!(Found::parse(text.as_bytes()).err(), Some(new), "{text}");
        }
        let text = r#"{"rustify": 1,
            "settings": {"lyric_size": 99, "offset": 1e9, "eco": true, "canvas": "yes", "connect_id": "theirs", "control": true, "output": "x", "pace": 1e300, "no_such_thing": 1, "player": {"audio_cache_limit_mb": 0, "autoplay": 3}},
            "look": {"zoom": 100, "library_width": -5, "theme": "../../session", "shapes": {"glass": {"--radius": 1e30, "--evil": 1}}, "eq_enabled": true},
            "equalizer": {"eq_preset": 5000}}"#;
        let found = Found::parse(text.as_bytes()).ok().unwrap();
        let (mut e, mut p) = (Extras::default(), user_data::Preferences::default());
        unpack(&mut e, &mut p, &Part::ALL, &found.file);
        assert_eq!((e.lyric_size, e.zoom, e.library_width, e.color_theme(), e.eco), (2, ZOOM_STEPS, 0., None, true));
        assert_eq!((e.connect_id.as_str(), e.control, e.output.as_deref(), e.eq_enabled), ("", false, None, false));
        assert!(e.pace.is_none_or(|p| p <= 3.) && p.autoplay && p.audio_cache_limit_mb == 64);
        assert_eq!(e.shapes["glass"].len(), 1);
    }
}
