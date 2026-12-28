//! Signs that move with the music: the five small bars beside what plays, and in the lively setting a light around
//! the play button and behind the cover, once in every bar of the song. They show the sound that is heard and
//! nothing that was made up, so they stand still in a silent break and stay where they were in a pause.
use super::*;
use rust_glass::geometry::{lerp, smoothstep};
use rustify_player::{Bands, BANDS};
use rustify_core::mix::Grid;
use std::time::Instant;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Beat {
    Off,
    /// Only the bars.
    #[default]
    Small,
    Lively,
}
impl Beat {
    pub const ALL: [Self; 3] = [Self::Off, Self::Small, Self::Lively];
}

/// The logo has these heights. The bars stand like this where nobody knows the sound.
const REST: [f32; BANDS] = [0.35, 0.73, 1., 0.62, 0.34];
/// Of the whole height, for a bar without a sound. It is a dot then.
const DOT: f32 = 0.15;
/// For so many seconds the output may owe the next sound before it counts as silence.
const GAP: f64 = 0.2;
/// The time in which a sound of full height is let go.
const HELD: f32 = 0.2;

/// What the signs of this frame show.
#[derive(Clone, Copy, Default)]
struct Felt {
    /// Nothing where the sound is not known, or is not to be shown.
    levels: Option<[f32; BANDS]>,
    /// How much of the light there is that comes with every bar of the song.
    light: f32,
    /// Nothing would change, so nobody has to ask for more frames.
    still: bool,
}
fn felt(ctx: &mut Context) -> Felt {
    ctx.try_get(Id::new("beat-felt")).unwrap_or_default()
}

/// What is known of the sound.
#[derive(Default)]
pub struct Feel {
    bands: Option<Box<Bands>>,
    raw: [f32; BANDS],
    pub(crate) shown: [f32; BANDS],
    pub(crate) known: bool,
    song: String,
    /// When it was looked at, and when there was a sound, in seconds.
    at: f64,
    heard: f64,
    pub(crate) light: f32,
}

/// How far a bar gets in `dt` seconds: at once and quickly down again in Spotify, softly in Music, where it takes
/// its time to sink.
fn follow(skin: Skin, now: f32, to: f32, dt: f32) -> f32 {
    let (rise, sink) = match skin {
        Skin::Spotify => (0.002, 0.07),
        Skin::Apple => (0.025, 0.3),
        Skin::Glass => (0.03, 0.12),
    };
    now + (to - now) * (1. - (-dt / if to > now { rise } else { sink }).exp())
}
/// The levels at `ms` of a song that is `length` long, from what Spotify drew of its sound. As with the sound
/// itself, every part is measured by the loudest of it in the last seconds.
pub fn drawn(wave: &[[u8; 3]], ms: u64, length: u64) -> Option<[f32; BANDS]> {
    if wave.is_empty() || length == 0 {
        return None;
    }
    let at = |ms: u64| (ms.min(length) as usize * wave.len() / length as usize).min(wave.len() - 1);
    let loudest = |since: u64, c: usize| wave[at(ms.saturating_sub(since))..=at(ms)].iter().map(|w| w[c]).max().unwrap_or(0) as f32;
    let [low, mid, high] = [0, 1, 2].map(|c| loudest(70, c) / loudest(8000, c).max(40.));
    Some([low, (low + mid) * 0.5, mid, (mid + high) * 0.5, high])
}
/// How much of the light there is at `ms`: it comes with the first beat of a bar and fades until the next.
fn light_at(grid: &Grid, ms: u64) -> f32 {
    let until = grid.beats.partition_point(|b| b.0 as u64 <= ms);
    let first = grid.beats[..until].iter().rev().take(16).find(|b| b.1);
    first.map_or(0., |b| {
        let age = (ms - b.0 as u64) as f32;
        smoothstep(0., 90., age) * (-(age - 90.).max(0.) / 380.).exp()
    })
}

/// How long it is until the next bar begins, in ms.
fn until_bar(grid: &Grid, ms: u64) -> Option<u64> {
    let next = grid.beats.partition_point(|b| b.0 as u64 <= ms);
    grid.beats[next..].iter().find(|b| b.1).map(|b| b.0 as u64 - ms)
}

impl Desk {
    /// Feels the sound for this frame, if the last one had a sign that shows it. The signs ask for the next frame
    /// as often as the time of the song is drawn anyway.
    pub fn feel(&mut self, ctx: &mut Context) {
        let seen = ctx.try_get::<u64>(Id::new("beat-seen")).is_some_and(|frame| frame + 2 >= ctx.frame);
        let still = self.extra.beat == Beat::Off || ctx.theme.reduce_motion;
        let lively = self.extra.beat == Beat::Lively && !still;
        if still || !seen && !lively {
            self.v.feel.light = 0.;
            return ctx.set(Id::new("beat-felt"), Felt { still, ..Felt::default() });
        }
        if self.local.taste.is_some() {
            // What is heard is not the song that these signs belong to, and that one waits.
            let levels = self.v.feel.known.then_some(self.v.feel.shown);
            return ctx.set(Id::new("beat-felt"), Felt { levels, light: 0., still: true });
        }
        let a = self.audio.clone();
        let (on, away) = (a.is_on(), self.remote_target().is_some());
        let song = a.now_playing.as_ref().map(|t| (t.uri.clone(), t.narration.is_some()));
        // In a pause nobody can hear how loud it is here, if it was not heard before.
        let drawing = away || !on && !self.v.feel.known;
        let grid = song.as_ref().filter(|s| (drawing || lively && on) && !s.1).and_then(|s| self.grid(&s.0));
        let level = a.dj_level;
        let time = ctx.time;
        let f = &mut self.v.feel;
        let dt = (time - f.at).clamp(0., 0.3) as f32;
        f.at = time;
        let (uri, speaks) = song.unwrap_or_default();
        if f.song != uri {
            // The bars of a song that nobody heard yet stand at rest.
            f.known &= on;
            f.song = uri
        }
        let skin = css::skin();
        if seen {
            let now = if drawing {
                // This computer does not hear it, but knows what the song looks like there.
                grid.as_ref().and_then(|g| drawn(&g.wave, a.position_ms, a.duration_ms))
            } else if speaks {
                on.then(|| [0.5, 0.85, 1., 0.8, 0.45].map(|k| k * level.clamp(0., 1.)))
            } else {
                f.bands.get_or_insert_default().read(self.player.equalizer(), Instant::now())
            };
            let first = !f.known && !on;
            match now {
                Some(raw) => {
                    // A drum is over sooner than a soft bar has risen, so it is held for a moment.
                    f.raw = std::array::from_fn(|b| raw[b].max(f.raw[b] - dt / HELD));
                    (f.heard, f.known) = (time, true)
                }
                None if drawing => f.known = false,
                // A song that loads or a hole in the stream. In a pause everything stays as it was.
                None if on && time - f.heard > GAP => f.raw = [0.; BANDS],
                None => (),
            }
            if first {
                f.shown = f.raw
            } else if on || now.is_some() {
                for (shown, raw) in f.shown.iter_mut().zip(f.raw) {
                    *shown = follow(skin, *shown, raw, dt)
                }
            }
        }
        let grid = grid.filter(|_| lively && a.is_playing());
        let light = grid.as_ref().map_or(0., |g| light_at(g, a.position_ms));
        f.light = if light > f.light { light } else { follow(Skin::Glass, f.light, light, dt) };
        if f.light < 0.01 {
            f.light = 0.
        }
        let felt = Felt { levels: f.known.then_some(f.shown), light: f.light, still: away && !f.known };
        if f.light > 0. {
            ask_again(ctx)
        } else if let Some(ms) = grid.and_then(|g| until_bar(&g, a.position_ms)) {
            ctx.request_repaint_after(Duration::from_millis(ms + 5))
        }
        ctx.set(Id::new("beat-felt"), felt)
    }
}
fn ask_again(ctx: &mut Context) {
    // Each step has the system put the whole window on the screen again. While another window is in use they make do
    // with the frames that the time of the song needs anyway.
    let ms = if ctx.quality == Quality::Low || !ctx.input.focused { 125 } else { 66 };
    ctx.request_repaint_after(Duration::from_millis(ms))
}

/// The five bars of the logo mark what plays, in a square of `size` around `mid`.
pub fn bars_in(ui: &mut Ui, mid: Vec2, size: f32, playing: bool, color: Color) {
    let frame = ui.ctx.frame;
    ui.ctx.set(Id::new("beat-seen"), frame);
    let Felt { levels, still, .. } = felt(ui.ctx);
    if playing && !still {
        ask_again(ui.ctx)
    }
    draw(ui, mid, size, levels, color)
}
/// The bars of music that plays somewhere else. Nobody here knows how loud it is, so they swing by themselves.
pub fn bars_elsewhere(ui: &mut Ui, mid: Vec2, size: f32, still: bool, color: Color) {
    let t = ui.ctx.time;
    let levels = (!still).then(|| std::array::from_fn(|i| swing(t, i)));
    if !still {
        ask_again(ui.ctx)
    }
    draw(ui, mid, size, levels, color)
}
/// How high bar `i` is at `t` seconds: two waves that hardly ever meet again.
fn swing(t: f64, i: usize) -> f32 {
    let (quick, slow) = ([6.9, 8.3, 7.4, 9.1, 6.1][i], [2.3, 1.7, 2.9, 2.1, 2.6][i]);
    (0.55 + 0.3 * (t * quick + i as f64 * 1.9).sin() + 0.15 * (t * slow).sin()) as f32
}
/// The bars of something that is muted.
pub fn mute_bars(ui: &mut Ui, mid: Vec2, size: f32, color: Color) {
    draw(ui, mid, size, Some([0.; BANDS]), color)
}
fn draw(ui: &mut Ui, mid: Vec2, size: f32, levels: Option<[f32; BANDS]>, color: Color) {
    let tall = |i: usize| size * levels.map_or(REST[i] * 0.8, |l| lerp(DOT, 1., l[i]));
    let x = |i: usize| mid.x + (i as f32 - 2.) * size * 0.2;
    let mut p = ui.painter();
    if css::spotify() && levels.is_some() {
        // Hard bars that stand on the ground.
        for i in 0..BANDS {
            p.fill(rect(x(i) - size * 0.065, mid.y + size * 0.5 - tall(i), size * 0.13, tall(i)), 0., color)
        }
        return;
    }
    let drops = !css::apple() && !css::spotify();
    // Loud neighbours run together, as drops do.
    let near = |i: usize| levels.filter(|_| drops && i + 1 < BANDS).map_or(0., |l| smoothstep(0.6, 1., l[i].min(l[i + 1])));
    for i in 0..BANDS {
        let (before, after) = (if i > 0 { near(i - 1) } else { 0. }, near(i));
        let wide = size * lerp(0.12, 0.17, before.max(after));
        p.fill(Rect::from_center_size(vec2(x(i), mid.y), vec2(wide.min(tall(i).max(wide * 0.9)), tall(i))), Corner::Capsule, color);
        if after > 0.02 {
            let neck = tall(i).min(tall(i + 1)) * 0.72 * after;
            p.fill(rect(x(i), mid.y - neck * 0.5, size * 0.2, neck), neck.min(size * 0.2) * 0.3, color)
        }
    }
}
/// The light around `a`, for something that lies on it. It is only there in the lively setting.
pub fn light(ui: &mut Ui, a: Rect, corner: Corner, color: Color) {
    let k = felt(ui.ctx).light;
    if k > 0. {
        let side = a.width().min(a.height());
        ui.painter().shadow(a.expand((side * 0.05).min(7.) * k), corner, (side * 0.32).clamp(9., 42.), color.fade(0.62 * k))
    }
}

#[test]
fn bars_of_others_never_stand_still() {
    for t in (0..400).map(|n| n as f64 * 0.066) {
        let now: [f32; BANDS] = std::array::from_fn(|i| swing(t, i));
        assert!(now.iter().all(|l| (0.09..=1.001).contains(l)), "{now:?}");
        assert!((0..BANDS).any(|i| (swing(t + 0.2, i) - now[i]).abs() > 0.05), "{t}");
    }
}
#[test]
fn bars_rise_and_sink_as_each_version_does() {
    let step = |skin, now, to| follow(skin, now, to, 0.066);
    assert!(step(Skin::Spotify, 0., 1.) > 0.99 && step(Skin::Spotify, 1., 0.) < 0.45, "hard and quick");
    assert!(step(Skin::Apple, 0., 1.) > 0.8 && step(Skin::Apple, 1., 0.) > 0.78, "fast up and slowly down");
    assert!(step(Skin::Glass, 0., 1.) > 0.7 && (0.5..0.7).contains(&step(Skin::Glass, 1., 0.)));
}
#[test]
fn a_song_on_another_device_is_read_from_its_picture() {
    let wave = [[0, 0, 0], [255, 0, 0], [0, 255, 51], [0, 0, 0]];
    assert_eq!(drawn(&wave, 0, 400), Some([0.; BANDS]));
    assert_eq!(drawn(&wave, 160, 400), Some([1., 0.5, 0., 0., 0.]));
    assert_eq!(drawn(&wave, 299, 400), Some([0., 0.5, 1., 1., 1.]));
    assert_eq!(drawn(&wave, 9000, 400), Some([0.; BANDS]));
    assert_eq!((drawn(&[], 5, 400), drawn(&wave, 5, 0)), (None, None));
}
#[test]
fn the_light_comes_once_in_a_bar() {
    let grid = Grid { beats: (0..12).map(|n| (1000 + n * 500, n % 4 == 0)).collect(), wave: Vec::new() };
    assert_eq!(light_at(&grid, 500), 0., "the song has no beat yet");
    assert!(light_at(&grid, 1100) > 0.9 && light_at(&grid, 1600) < 0.4, "not with the second beat");
    assert!(light_at(&grid, 2990) < 0.02 && light_at(&grid, 3095) > 0.9);
    assert_eq!(light_at(&Grid::default(), 500), 0.);
    assert_eq!((until_bar(&grid, 400), until_bar(&grid, 1000), until_bar(&grid, 5400)), (Some(600), Some(2000), None));
}
