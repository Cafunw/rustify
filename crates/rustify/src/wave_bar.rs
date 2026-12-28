//! The song in place of the line of its time: low where it is quiet, and high where it is loud. Songs that have no
//! waveform keep the plain line.
use super::*;
use rust_glass::geometry::{lerp, smoothstep};
use rustify_core::mix::Grid;
use rustify_player::{outline, StreamDecoder};
use std::path::{Path, PathBuf};

/// A song is kept in so many parts, which is about as many as the widest bar shows.
const PARTS: usize = 256;
/// The songs whose waves stay in memory.
const KEPT: usize = 16;
/// The next song is asked for when so little is left of this one, so that one wave turns into the other.
const AHEAD: u64 = 30_000;
/// A bar waits so long for the wave of a new song before it becomes a line.
const PATIENCE: f64 = 1.5;
/// Songs are looked for on the disk again after so long, as one that plays gets there on the way.
const AGAIN: f64 = 20.;
/// Longer recordings would take many seconds to read, and say little in so few parts.
const LONGEST: u64 = 30 * 60_000;
/// From one bar to the next, and how wide a bar is.
const STEP: f32 = 3.;
const WIDE: f32 = 2.;

/// How high each part of a song is, up to 255.
pub type Shape = Arc<[u8; PARTS]>;
/// The wave of a song, or why there is none.
pub struct News(String, Result<Shape, Without>);
/// Where a song has no wave, so that nobody looks there again: Spotify has said so, or all of the song was read.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Without {
    asked: bool,
    read: bool,
}

enum Known {
    /// The work on it ends when this is dropped.
    Asked(#[allow(dead_code)] Arc<()>),
    Is(Shape),
    /// Since when.
    Missing(f64, Without),
}
/// Whether to look for the wave of a song at `now`, and then whether to ask Spotify and whether to read the song.
fn looks(known: Option<&Known>, now: f64) -> Option<(bool, bool)> {
    match known {
        None => Some((true, true)),
        Some(Known::Missing(at, w)) if !(w.asked && w.read) && now - at > AGAIN => Some((!w.asked, !w.read)),
        _ => None,
    }
}

pub struct Wave {
    known: HashMap<String, Known>,
    /// The song that is shown, and since when.
    song: String,
    came: f64,
    /// It changes from one to the other from that moment on.
    from: [f32; PARTS],
    to: Option<Shape>,
    since: f64,
    /// How much of the wave there is, and how much of the line is not.
    shown: f32,
    /// How awake it is. It lies lower while the song is paused.
    awake: f32,
    /// What is heard of the song, which the plain line shows as well.
    pub groove: groove::Groove,
    /// When something else has last shown it.
    pub wanted: Option<Instant>,
}
impl Default for Wave {
    fn default() -> Self {
        Self { known: HashMap::new(), song: String::new(), came: 0., from: [0.; PARTS], to: None, since: f64::MIN, shown: 0., awake: 1., groove: Default::default(), wanted: None }
    }
}

/// The parts of a song from how loud it is over time. The difference between its quiet and its loud ones is stretched,
/// as most songs are nearly as loud all the way.
fn shape(loud: &[f32]) -> Option<Shape> {
    if loud.len() < 16 {
        return None;
    }
    let part = |n: usize| {
        let from = n * loud.len() / PARTS;
        let some = &loud[from..((n + 1) * loud.len() / PARTS).max(from + 1)];
        some.iter().sum::<f32>() / some.len() as f32
    };
    let all: [f32; PARTS] = std::array::from_fn(part);
    let mut sorted = all;
    sorted.sort_by(f32::total_cmp);
    let (low, high) = (sorted[PARTS / 20] * 0.7, sorted[PARTS * 49 / 50]);
    // Silence has no shape, and neither has what cannot be read.
    if !high.is_finite() || high < 1e-3 {
        return None;
    }
    Some(Arc::new(all.map(|v| (((v - low) / (high - low)).clamp(0., 1.).powf(1.2) * 255.) as u8)))
}
/// How loud a song is from what Spotify draws of it, which knows its lows, mids and highs.
fn loud(grid: &Grid) -> Vec<f32> {
    grid.wave.iter().map(|[low, mid, high]| (*low as f32 * 0.45 + *mid as f32 * 0.35 + *high as f32 * 0.2) / 255.).collect()
}
/// How far a part of the wave at `x` is on its way from one song to the next, `t` seconds after it began. The beginning
/// goes first.
fn come(skin: Skin, x: f32, t: f32) -> f32 {
    match skin {
        Skin::Spotify => {
            let t = ((t - 0.12 * x) / 0.18).clamp(0., 1.);
            1. - (1. - t).powi(3)
        }
        Skin::Apple => smoothstep(0., 0.5, t - 0.2 * x),
        // Glass goes a little too far and back.
        Skin::Glass => {
            let t = (t - 0.3 * x).max(0.);
            1. - (-9. * t).exp() * ((15. * t).cos() + 0.6 * (15. * t).sin())
        }
    }
}
/// That is over after so long.
const LASTS: f64 = 0.9;

fn folder() -> PathBuf {
    cover_cache::dir().with_file_name("waves")
}
/// The name of a song among the waves on the disk. A file that was changed has another one.
fn name(uri: &str, file: Option<&Path>) -> u64 {
    let size = file.and_then(|f| std::fs::metadata(f).ok()).map_or(0, |m| m.len());
    uri.bytes().chain(size.to_le_bytes()).fold(0xcbf29ce484222325, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}
/// There are so many places at most, so that this never grows large. A song may take the one of another.
const PLACES: u64 = 4096;
fn keep(folder: &Path, name: u64, shape: &Shape) {
    let at = folder.join(format!("{:03x}", name % PLACES));
    let part = at.with_extension("part");
    let all = [name.to_le_bytes().as_slice(), shape.as_slice()].concat();
    let _ = std::fs::create_dir_all(folder).and_then(|_| std::fs::write(&part, all)).and_then(|_| std::fs::rename(&part, at));
}
fn kept(folder: &Path, name: u64) -> Option<Shape> {
    let all = std::fs::read(folder.join(format!("{:03x}", name % PLACES))).ok()?;
    Some(Arc::new(all.strip_prefix(&name.to_le_bytes())?.try_into().ok()?))
}
/// Forgets the waves on the disk, with the rest of what is kept for speed.
pub fn clear() -> std::io::Result<()> {
    match std::fs::remove_dir_all(folder()) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

impl Jobs {
    /// Finds the wave of a song: where it was kept, at Spotify if `ask`, or if `read` in the song itself, once that is on
    /// the disk.
    fn wave(&self, uri: String, grid: Option<Arc<Grid>>, (ask, read): (bool, bool), wanted: std::sync::Weak<()>) {
        let j = self.clone();
        let sp = rustify_core::SpClient::new(self.api.clone());
        tokio::spawn(async move {
            let local = local_files::is_local_uri(&uri);
            let file = local.then(|| local_files::path_for_uri(&uri)).flatten();
            let (song, own) = (uri.clone(), file.clone());
            let found = tokio::task::spawn_blocking(move || {
                let name = name(&song, own.as_deref());
                (kept(&folder(), name), name)
            });
            let Ok((mut found, name)) = found.await else { return };
            let old = found.is_some();
            let ask = ask && uri.starts_with("spotify:track:");
            let mut asked = !ask;
            #[cfg(feature = "lab")]
            let grid = if lab::fixture::active() { Some(Arc::new(lab::fixture::song(&uri))) } else { grid };
            if found.is_none() && ask {
                let grid = match grid {
                    Some(grid) => Ok(grid),
                    None => sp.grid(&uri).await.map(Arc::new),
                };
                asked = grid.is_ok();
                found = grid.ok().and_then(|g| shape(&loud(&g)))
            }
            let song = uri.clone();
            let found = tokio::task::spawn_blocking(move || {
                let mut done = !read;
                let found = found.or_else(|| {
                    if done {
                        return None;
                    }
                    let song = match local {
                        true => StreamDecoder::file(&file?).ok()?,
                        // There every song is on the disk, and silent.
                        #[cfg(feature = "lab")]
                        false if lab::fixture::active() => return None,
                        false => StreamDecoder::cached(AudioCache::default_dir().open(&song)?.1).ok()?,
                    };
                    let loud = outline(song, || wanted.strong_count() > 0);
                    // To read all of it once more takes as long and finds the same.
                    done = wanted.strong_count() > 0;
                    shape(&loud?)
                });
                if let Some(shape) = found.as_ref().filter(|_| !old) {
                    keep(&folder(), name, shape)
                }
                found.ok_or(Without { asked, read: done })
            });
            j.send(Event::Wave(News(uri, found.await.unwrap_or(Err(Without { asked, read: true })))))
        });
    }
}

impl Wave {
    fn heights(&self, ctx: &Context) -> [f32; PARTS] {
        let (t, skin) = ((ctx.time - self.since).min(60.) as f32, css::skin());
        let still = ctx.theme.reduce_motion || ctx.time - self.since > LASTS;
        std::array::from_fn(|n| {
            let to = self.to.as_ref().map_or(0., |s| s[n] as f32 / 255.);
            if still { to } else { lerp(self.from[n], to, come(skin, n as f32 / PARTS as f32, t)) }
        })
    }
    /// Turns into another one from here on.
    fn turn(&mut self, ctx: &Context, to: Option<Shape>) {
        if self.to != to {
            self.from = self.heights(ctx);
            (self.to, self.since) = (to, ctx.time)
        }
    }
    /// How much of the line is to be left out, as this is there.
    pub fn shown(&self) -> f32 {
        self.shown
    }
    /// The wave of a song, up to 255, once it is known.
    pub fn of(&self, uri: &str) -> Option<Shape> {
        self.known.get(uri).and_then(|k| if let Known::Is(shape) = k { Some(shape.clone()) } else { None })
    }
    /// Draws the song in `a`, which is as high as its loudest part, with `value` of it in the first of the `colors` and the
    /// rest in the other one. `near` says how much the pointer is on it and where.
    pub fn paint(&self, ui: &mut Ui, a: Rect, value: f32, [past, rest]: [Color; 2], near: (f32, f32)) {
        if self.shown < 0.01 {
            return;
        }
        if ui.ctx.time - self.since < LASTS && !ui.ctx.theme.reduce_motion {
            ui.ctx.request_repaint()
        }
        let heights = self.heights(ui.ctx);
        let count = (((a.width() + STEP - WIDE) / STEP) as usize).max(1);
        let skin = css::skin();
        // On whole pixels, where the bars are all as sharp.
        let ppp = ui.ctx.pixels_per_point;
        let snap = |v: f32| (v * ppp).round() / ppp;
        let (left, mid) = (snap(a.left()), a.center().y);
        let (value, high) = (value.clamp(0., 1.), a.height() * lerp(0.6, 1., self.awake));
        let edge = left + value * a.width();
        let corner = Corner::Circular(if skin == Skin::Spotify { 0.5 } else { WIDE * 0.5 });
        let accent = accent_color();
        let mut p = ui.painter();
        for n in 0..count {
            let from = n * PARTS / count;
            let some = &heights[from..((n + 1) * PARTS / count).max(from + 1)];
            let mut tall = some.iter().sum::<f32>() / some.len() as f32;
            let x = left + n as f32 * STEP;
            let mut color = rest.lerp(past, (value * count as f32 - n as f32).clamp(0., 1.));
            match skin {
                // It rises towards the pointer.
                Skin::Glass => tall += near.0 * 0.28 * (-((x - near.1) / 16.).powi(2)).exp(),
                // What the pointer would skip or play again is in between.
                Skin::Spotify if (x > edge) != (x > near.1) => color = rest.lerp(past, if x > edge { 0.45 * near.0 } else { 1. - 0.45 * near.0 }),
                _ => (),
            }
            let light = self.groove.light((x + WIDE * 0.5 - left) / a.width()) * if skin == Skin::Apple { 0.5 * near.0 } else { 0.55 + 0.25 * near.0 };
            if light > 0.01 {
                color = color.lerp(if skin == Skin::Spotify { accent.lerp(WHITE, 0.4) } else { WHITE }, light)
            }
            let heard = self.groove.high((x + WIDE * 0.5 - left) / a.width());
            let h = ((WIDE + (high - WIDE) * tall).min(a.height() * 1.15) * heard).max(lerp(1., WIDE, heard));
            p.fill(Rect::from_center_size(vec2(x + WIDE * 0.5, mid), vec2(WIDE, h)), corner, color.fade(self.shown))
        }
        if skin == Skin::Spotify && near.0 > 0.01 {
            let line = Rect::from_center_size(vec2(edge, mid), vec2(2., a.height() + 4.));
            p.fill(line, Corner::Circular(1.), WHITE.fade(self.shown * near.0))
        }
    }
}

impl Desk {
    pub fn wave_news(&mut self, ctx: &mut Context, News(uri, found): News) {
        let known = &mut self.v.wave.known;
        // Nobody waits for it any more if it is not there.
        if let Some(k) = known.get_mut(&uri) {
            *k = found.map_or_else(|w| Known::Missing(ctx.time, w), Known::Is);
            ctx.request_repaint()
        }
    }
    /// Has the wave of what plays ready, and turns the last one into it.
    pub fn wave_tick(&mut self, ctx: &mut Context) {
        // Whoever sets where a song begins and ends sees it as well.
        let parts = self.v.wave.wanted.is_some_and(|at| at.elapsed() < Duration::from_secs(1));
        if !self.extra.wave_bar && !parts && self.v.wave.shown == 0. {
            if !self.v.wave.known.is_empty() {
                self.v.wave = Wave { groove: std::mem::take(&mut self.v.wave.groove), ..Wave::default() }
            }
            return;
        }
        let a = self.audio.clone();
        let named = |t: &Track| Some(t.uri.clone()).filter(|_| t.narration.is_none() && t.duration_ms <= LONGEST);
        let now = a.now_playing.as_ref().filter(|_| (self.extra.wave_bar || parts) && a.duration_ms <= LONGEST).and_then(named);
        if let Some(now) = &now {
            self.want_wave(ctx, now);
            if a.duration_ms.saturating_sub(a.position_ms) < AHEAD && a.playing {
                if let Some(next) = a.upcoming.first().and_then(|u| named(&u.track)) {
                    self.want_wave(ctx, &next)
                }
            }
        }
        let w = &mut self.v.wave;
        let song = now.unwrap_or_default();
        if w.song != song {
            (w.song, w.came) = (song, ctx.time);
            // The work on the others is not needed any more.
            let next = a.upcoming.first().map(|u| &u.track.uri);
            let (own, many) = (&w.song, w.known.len() > KEPT);
            w.known.retain(|u, k| u == own || Some(u) == next || !many && matches!(k, Known::Is(_)))
        }
        let (to, waits) = match w.known.get(&w.song) {
            Some(Known::Is(shape)) => (Some(shape.clone()), false),
            Some(Known::Asked(_)) => (None, ctx.time - w.came < PATIENCE),
            _ => (None, false),
        };
        if waits {
            ctx.request_repaint_after(Duration::from_millis(100))
        }
        let there = self.extra.wave_bar && (to.is_some() || waits && w.shown > 0.5);
        // While it goes it keeps what it was, and one that comes to the plain line grows out of it.
        if there {
            if w.shown == 0. {
                (w.from, w.to, w.since) = ([0.; PARTS], None, f64::MIN)
            }
            w.turn(ctx, to)
        }
        let tuning = match css::skin() {
            Skin::Spotify => motion::SWIFT,
            _ => Tuning::SMOOTH,
        };
        w.shown = ctx.animate_bool(Id::new("wave-shown"), there, tuning).clamp(0., 1.);
        w.awake = ctx.animate_bool(Id::new("wave-awake"), a.playing && !a.paused, tuning).clamp(0., 1.2)
    }
    fn want_wave(&mut self, ctx: &Context, uri: &str) {
        let Some(how) = looks(self.v.wave.known.get(uri), ctx.time) else { return };
        let wanted = Arc::new(());
        // The mix has it already for some.
        let grid = self.mixer.grids.get(uri).cloned().flatten();
        self.jobs.wave(uri.into(), grid, how, Arc::downgrade(&wanted));
        self.v.wave.known.insert(uri.into(), Known::Asked(wanted));
    }
    pub fn wave_settings(&mut self, ui: &mut Ui) {
        if self.setting_switch(ui, tr("Waveform as the progress bar"), self.extra.wave_bar) {
            self.extra.wave_bar ^= true;
            self.save()
        }
        if self.v.settings_query.trim().is_empty() {
            let style = TextStyle::new(14.).wrap(ui.available_width());
            ui.styled_text(tr("Shows where a song is quiet and where it is loud. A song without a waveform keeps the plain bar."), style, muted_color());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_song_is_not_read_twice_for_nothing() {
        let after = |asked, read, seconds: f64| looks(Some(&Known::Missing(100., Without { asked, read })), 100. + seconds);
        assert_eq!(looks(None, 100.), Some((true, true)));
        assert_eq!(after(true, false, AGAIN + 1.), Some((false, true)), "it may have come to the disk by now");
        assert_eq!(after(false, true, AGAIN + 1.), Some((true, false)), "there was no answer");
        assert_eq!(after(true, true, 9_000.), None);
        assert_eq!(after(false, false, AGAIN - 1.), None, "not at once");
    }
    #[test]
    fn a_song_has_a_shape() {
        // A quiet beginning, a loud middle that is louder at its end, and silence.
        let loud: Vec<f32> = (0..4000).map(|n| [0.3, 0.55, 0.6, 0.][n / 1000]).collect();
        let s = shape(&loud).unwrap();
        assert!(s[10] < s[80] && s[80] < s[150] && s[250] == 0, "{s:?}");
        assert!(s[150] > 240 && s[10] > 60);
        // One that is as loud all the way is that high, and short ones still have all parts.
        assert!(shape(&[0.4; 2000]).unwrap().iter().all(|v| *v == 255));
        assert!(shape(&[0.1, 0.9].repeat(10)).unwrap().iter().any(|v| *v > 200));
        // What has none keeps its line.
        assert!(shape(&[0.; 2000]).is_none() && shape(&[0.5; 3]).is_none() && shape(&[]).is_none() && shape(&[f32::NAN; 400]).is_none());
        let grid = Grid { beats: Vec::new(), wave: vec![[255, 255, 255], [255, 0, 0]] };
        assert!((super::loud(&grid)[0] - 1.).abs() < 1e-3 && (super::loud(&grid)[1] - 0.45).abs() < 1e-3);
    }

    #[test]
    fn a_shape_is_read_from_the_disk_again() {
        let dir = std::env::temp_dir().join(format!("rustify-waves-{}", std::process::id()));
        let (a, b) = (shape(&[0.2, 0.8].repeat(400)).unwrap(), shape(&[0.8, 0.2, 0.4].repeat(300)).unwrap());
        assert!(kept(&dir, 5).is_none());
        keep(&dir, 5, &a);
        assert_eq!(kept(&dir, 5).as_deref(), Some(&*a));
        // Another song at the same place takes it, and is not mistaken for the first one.
        assert!(kept(&dir, 5 + PLACES).is_none());
        keep(&dir, 5 + PLACES, &b);
        assert!(kept(&dir, 5).is_none() && kept(&dir, 5 + PLACES).as_deref() == Some(&*b));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
        assert!(name("spotify:track:a", None) != name("spotify:track:b", None));
    }

    #[test]
    fn one_wave_turns_into_another() {
        for skin in [Skin::Glass, Skin::Spotify, Skin::Apple] {
            for x in [0., 0.5, 1.] {
                assert!(come(skin, x, 0.).abs() < 1e-3, "{skin:?}: it begins where it was");
                assert!((come(skin, x, LASTS as f32) - 1.).abs() < 0.03, "{skin:?} at {x}: {}", come(skin, x, LASTS as f32));
            }
            assert!(come(skin, 0., 0.15) > come(skin, 1., 0.15), "{skin:?}: the beginning goes first");
        }
    }
}
