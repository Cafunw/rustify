//! The visualizer: a picture as large as the window that moves with the sound that is heard, in the colors of the
//! cover. The pictures are painted by visual.wgsl. This decides what they are told, when a new one is painted at
//! all, and draws the few controls over them, which go as soon as the pointer rests.
use super::*;
use menus::Menu;
use rust_glass::animation::Spring;
use rust_glass::context::Cursor;
use rust_glass::geometry::{lerp, smoothstep};
use rust_glass::Shader;
use rustify_core::mix::Grid;
use rustify_player::{Tones, Scope, BANDS, TONES};
use std::collections::VecDeque;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Scene {
    /// Pieces of glass that swell and run into each other.
    Drops,
    /// Cloth with light on its folds.
    Silk,
    /// The tones side by side.
    Bars,
    /// The last seconds, line behind line.
    Ridges,
    /// A ring that leaves its color behind.
    Ink,
}
impl Scene {
    pub const ALL: [Self; 5] = [Self::Drops, Self::Silk, Self::Bars, Self::Ridges, Self::Ink];
    /// The one that is most like the rest of this version.
    fn usual(skin: Skin) -> Self {
        match skin {
            Skin::Glass => Self::Drops,
            Skin::Spotify => Self::Bars,
            Skin::Apple => Self::Silk,
        }
    }
    pub fn next(self) -> Self {
        let n = Self::ALL.iter().position(|s| *s == self).unwrap_or(0);
        Self::ALL[(n + 1) % Self::ALL.len()]
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Drops => tr("Drops|picture"),
            Self::Silk => tr("Silk|picture"),
            Self::Bars => tr("Bars|picture"),
            Self::Ridges => tr("Ridges|picture"),
            Self::Ink => tr("Ink|picture"),
        }
    }
    fn shader(self) -> Shader {
        let entry = match self {
            Self::Drops => "scene_drops",
            Self::Silk => "scene_silk",
            Self::Bars => "scene_bars",
            Self::Ridges => "scene_ridges",
            Self::Ink => "scene_ink",
        };
        Shader { source: include_str!("visual.wgsl"), entry }
    }
    /// How many lines of pixels it needs to look sharp. The soft ones are painted smaller than a large screen.
    fn lines(self, weak: bool) -> f32 {
        match (self, weak) {
            (Self::Bars, false) => 1600.,
            (Self::Ridges, false) => 1200.,
            (_, false) => 900.,
            (Self::Bars, true) => 900.,
            (_, true) => 540.,
        }
    }
}

/// What the listener chose.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Choice {
    pub scene: Option<Scene>,
    /// Another picture comes by itself, with a bar of the song.
    pub roams: bool,
    /// The lyrics are on the picture, which is darker then.
    pub words: bool,
}
/// What the menu of the pictures does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pick {
    Next,
    Scene(Scene),
    Roam,
}

/// How many lines the ridges have, and how many come in a second.
const ROWS: usize = 34;
const ROWS_A_SECOND: f32 = 15.;
/// The controls stay this long after the pointer moved, in seconds.
const AWAKE: f64 = 2.8;
/// The title of a new song is told for so long.
const TOLD: f64 = 5.;
/// So long a picture stays at least while they change by themselves, and at most where the bars are not known.
const STAYS: f64 = 24.;
const STAYS_AT_MOST: f64 = 40.;
/// Between two pictures. 72 a second on a screen that shows 144, and all of them on one with 60.
const STEP: Duration = Duration::from_millis(13);
const SLOW_STEP: Duration = Duration::from_millis(30);
/// For so many seconds the output may owe the next sound before it counts as silence.
const GAP: f64 = 0.2;

#[derive(Default)]
pub struct Visual {
    pub open: bool,
    /// How far it covers the window.
    t: f32,
    /// What it grew from.
    from: Rect,
    /// The window filled the screen before it was opened.
    full_before: bool,
    image: Option<ImageId>,
    scope: Option<Box<Scope>>,
    pub(crate) flow: Flow,
    colors: Option<[Color; 3]>,
    pub(crate) scene: Option<Scene>,
    /// When the picture was changed.
    since: f64,
    /// The size of the picture that is there, and which window it was painted for.
    size: (u32, u32),
    song: String,
    told: f64,
    /// Until when the controls are shown, and where the pointer was last.
    awake: f64,
    pointer: Option<Vec2>,
    pub(crate) at_rest: bool,
    /// How many pictures were painted.
    pub(crate) painted: u64,
    /// When the sound was asked for, and when there was one.
    at: f64,
    heard: f64,
    /// Nobody knows how the song sounds, as on some other devices.
    pub(crate) deaf: bool,
    bar: usize,
}
impl Visual {
    /// How far it is open, from 0 to 1.
    pub fn way(&self) -> f32 {
        self.t.clamp(0., 1.)
    }
    /// Its picture goes with the window, and is painted again once there is one.
    pub fn sleep(&mut self) {
        self.image = None
    }
    /// Nothing of the window behind it is seen.
    pub fn covers(&self) -> bool {
        self.open && self.t >= 0.999
    }
    /// Nothing but the picture is to be seen, not even the buttons of the window.
    pub fn alone(&self) -> bool {
        self.covers() && self.at_rest
    }
}

/// What the picture is told about the sound, and how it follows it.
pub(crate) struct Flow {
    raw: [f32; TONES],
    pub(crate) tones: [f32; TONES],
    tops: [f32; TONES],
    rows: VecDeque<[f32; TONES]>,
    /// How far the next row is on its way.
    phase: f32,
    hit: f32,
    /// How fast everything moves by itself. It takes a moment to begin and to end.
    pub(crate) speed: f32,
    /// How far it has moved: by itself, by the lows and by the highs.
    pub(crate) travel: [f32; 3],
    lows: f32,
}
impl Default for Flow {
    fn default() -> Self {
        Self {
            raw: [0.; TONES],
            tones: [0.; TONES],
            tops: [0.; TONES],
            rows: VecDeque::from(vec![[0.; TONES]; ROWS]),
            phase: 0.,
            hit: 0.,
            speed: 0.,
            // Somewhere on its way, where the drops are apart.
            travel: [11., 0., 0.],
            lows: 0.,
        }
    }
}
fn part(tones: &[f32]) -> f32 {
    tones.iter().sum::<f32>() / tones.len().max(1) as f32
}
/// How far something gets in `dt` seconds that takes `time` for most of the way.
fn way(dt: f32, time: f32) -> f32 {
    1. - (-dt / time).exp()
}
impl Flow {
    /// Lows, middle and highs.
    fn parts(&self) -> [f32; 3] {
        [part(&self.tones[..11]), part(&self.tones[11..30]), part(&self.tones[30..])]
    }
    /// Goes on by `dt` seconds. `heard` is what came since the last time, `on` whether there is music at all, and
    /// `gently` is for who wants less motion: then nothing moves by itself, and the rest takes its time.
    fn step(&mut self, heard: Option<Tones>, on: bool, dt: f32, skin: Skin, gently: bool) {
        for (n, raw) in self.raw.iter_mut().enumerate() {
            let now = heard.map_or(0., |h| h.tones[n]);
            // Without news the last sound is let go, and a drum is over sooner than it was seen.
            *raw = now.max(*raw - dt / 0.18)
        }
        let (rise, sink) = match skin {
            _ if gently => (0.5, 0.9),
            Skin::Spotify => (0.012, 0.075),
            Skin::Glass => (0.030, 0.14),
            Skin::Apple => (0.050, 0.26),
        };
        for (n, shown) in self.tones.iter_mut().enumerate() {
            let to = self.raw[n];
            *shown += (to - *shown) * way(dt, if to > *shown { rise } else { sink });
            if *shown < 0.002 {
                *shown = 0.
            }
            self.tops[n] = shown.max(self.tops[n] - dt * 0.42)
        }
        let goal = if on && !gently { 1. } else { 0. };
        self.speed += (goal - self.speed) * way(dt, if on { 0.35 } else { 0.55 });
        if (goal - self.speed).abs() < 0.004 {
            self.speed = goal
        }
        self.hit = if gently { 0. } else { heard.map_or(0., |h| h.hit).max(self.hit - dt / 0.32) };
        let [low, mid, high] = self.parts();
        let loud = (low + mid + high) / 3.;
        for (travel, by) in self.travel.iter_mut().zip([0.45 + 0.95 * loud, low * 1.6, high * 1.6]) {
            *travel += dt * self.speed * by
        }
        if gently {
            self.rows[0] = self.tones;
            return;
        }
        self.phase += dt * self.speed * ROWS_A_SECOND;
        while self.phase >= 1. {
            self.phase -= 1.;
            self.rows.pop_back();
            self.rows.push_front(self.tones)
        }
    }
    /// Another picture would be the same as this one.
    fn still(&self) -> bool {
        self.speed == 0. && self.hit == 0. && self.tones.iter().chain(&self.tops).chain(&self.raw).all(|t| *t == 0.)
    }
    /// The sound of another device from what Spotify has drawn of it.
    fn drawn(&mut self, levels: [f32; BANDS]) -> Tones {
        let tones = std::array::from_fn(|n| {
            let x = n as f32 / (TONES - 1) as f32 * (BANDS - 1) as f32;
            let i = (x as usize).min(BANDS - 2);
            lerp(levels[i], levels[i + 1], smoothstep(0., 1., x - i as f32))
        });
        let hit = ((levels[0] - self.lows) * 1.6 - 0.2).clamp(0., 1.);
        self.lows = levels[0];
        Tones { tones, hit }
    }
}

/// As many pixels as a picture has for a window of `px`, with the same shape.
fn pixels(px: Vec2, scene: Scene, weak: bool) -> (u32, u32) {
    let k = (scene.lines(weak) / px.y.max(1.)).min(1.);
    (((px.x * k).round() as u32).max(1), ((px.y * k).round() as u32).max(1))
}
fn packed(tones: &[f32; TONES]) -> impl Iterator<Item = [f32; 4]> + '_ {
    tones.as_chunks::<4>().0.iter().copied()
}
/// Where the drops are, how large, and in which color.
fn drops(flow: &Flow, wide: f32) -> impl Iterator<Item = [f32; 4]> + '_ {
    const DROPS: usize = 9;
    (0..DROPS).map(move |n| {
        let k = n as f32;
        let own = (k * 0.618).fract();
        let t = flow.travel[0];
        let level = part(&flow.tones[n * 5..n * 5 + 6]);
        let (a, b) = (t * (0.17 + 0.09 * own) + k * 2.4, t * (0.21 - 0.08 * own) + k * 1.7);
        let x = (a.sin() * 0.72 + (b * 0.6 + k).cos() * 0.28) * wide * 0.40;
        let y = (b.cos() * 0.75 + (a * 0.7).sin() * 0.25) * 0.36;
        [x, y, 0.040 + 0.038 * own + 0.125 * level * (1.15 - 0.35 * own), k / DROPS as f32]
    })
}

/// Three colors of a picture that are as far from each other as it has them, the one there is most of first.
pub fn palette(w: u32, h: u32, rgba: &[u8]) -> [u32; 3] {
    const HUES: usize = 24;
    const SIDE: u32 = 48;
    // The last one is for what has no color.
    let mut bins = [[0f32; 4]; HUES + 1];
    if w == 0 || h == 0 || rgba.len() < (w * h * 4) as usize {
        return [0x8a8a8a; 3];
    }
    for (y, x) in (0..SIDE.min(h)).flat_map(|y| (0..SIDE.min(w)).map(move |x| (y, x))) {
        let at = ((y * h / SIDE.min(h)) * w + x * w / SIDE.min(w)) as usize * 4;
        let [r, g, b] = [0, 1, 2].map(|c| rgba[at + c] as f32 / 255.);
        let (hue, sat, val) = Color::rgb(r, g, b).to_hsv();
        let vivid = sat * val;
        let (bin, weight) = if vivid < 0.12 { (HUES, 0.05 + 0.25 * val) } else { ((hue * HUES as f32) as usize % HUES, 0.1 + vivid * vivid.sqrt()) };
        for (sum, c) in bins[bin].iter_mut().zip([r, g, b, 1.]) {
            *sum += c * weight
        }
    }
    let of = |b: &[f32; 4]| Color::rgb(b[0] / b[3], b[1] / b[3], b[2] / b[3]);
    let apart = |a: Color, b: Color| ((a.r - b.r).powi(2) + (a.g - b.g).powi(2) + (a.b - b.b).powi(2)).sqrt();
    let mut found: Vec<Color> = Vec::new();
    while found.len() < 3 {
        // What there is a lot of, and that is not there yet.
        let score = |b: &[f32; 4]| b[3].sqrt() * found.iter().map(|f| apart(*f, of(b))).fold(0.8, f32::min).max(0.01).powf(1.3);
        let best = bins.iter().filter(|b| b[3] > 0.).max_by(|a, b| score(a).total_cmp(&score(b)));
        let Some(c) = best.map(of) else { break };
        found.push(match found.iter().map(|f| apart(*f, c)).fold(f32::MAX, f32::min) {
            // The picture has no other one, so its neighbors on the wheel of colors stand in.
            near if near < 0.10 => turned(found[0], if found.len() == 1 { 0.075 } else { -0.085 }, if found.len() == 1 { 0.74 } else { 1.2 }),
            _ => c,
        })
    }
    [0, 1, 2].map(|n| found.get(n).map_or(0x8a8a8a, |c| c.to_hex()))
}
/// The color `by` of a turn further on the wheel, and `light` times as bright.
fn turned(c: Color, by: f32, light: f32) -> Color {
    let (h, s, v) = c.to_hsv();
    Color::from_hsv(h + by, s, (v * light).clamp(0.12, 1.))
}
/// The colors as a picture in the dark needs them: none of them black, and none of them so pale that white words on
/// it are lost.
pub fn lit(colors: [u32; 3]) -> [Color; 3] {
    colors.map(|c| {
        let c = Color::hex(c);
        let (h, s, v) = c.to_hsv();
        Color::from_hsv(h, if s < 0.08 { s } else { (s * 1.12).min(0.92) }, v.clamp(0.52, 0.94) - 0.10 * (0.4 - s).max(0.))
    })
}
/// The dark behind it.
fn ground(c: Color, skin: Skin) -> Color {
    let (h, s, _) = c.to_hsv();
    match skin {
        // Flat, and dark enough to be a part of the window.
        Skin::Spotify => Color::from_hsv(h, s * 0.72, 0.15),
        Skin::Glass => Color::from_hsv(h, s * 0.80, 0.11),
        Skin::Apple => Color::from_hsv(h, s * 0.70, 0.13),
    }
}
/// How many bars of the song have begun at `ms`.
fn bars(grid: &Grid, ms: u64) -> usize {
    grid.beats.iter().take_while(|b| b.0 as u64 <= ms).filter(|b| b.1).count()
}
/// Whether another picture comes now, `age` seconds after the last one. `begins` says that a bar begins, where the
/// bars are known.
fn moves_on(age: f64, begins: Option<bool>, hit: f32) -> bool {
    age > STAYS && begins.unwrap_or(hit > 0.55) || age > STAYS_AT_MOST
}

impl Desk {
    /// Opens the visualizer from the button that was pressed, or from the cover of the player.
    pub fn open_visual(&mut self, ctx: &mut Context) {
        if self.v.visual.open {
            return;
        }
        let cover = Some(self.v.player_art).filter(|a| a.width() > 1.).unwrap_or(Rect::from_center_size(ctx.screen.center(), vec2(80., 80.)));
        let from = pressed_button(ctx).unwrap_or(cover);
        ctx.close_popups();
        self.dj.open = false;
        (self.v.search_history_open, self.v.suggest_open) = (false, false);
        ctx.set_focus(None);
        // The page has its places and its motion back when it is seen again, however long that takes.
        ctx.set_retention(Duration::from_secs(48 * 3600));
        let (time, full) = (ctx.time, self.v.fullscreen);
        let v = &mut self.v.visual;
        // One that is on its way out turns around.
        if v.t <= 0. {
            *v = Visual { from, full_before: full, ..Default::default() }
        }
        (v.open, v.awake, v.told, v.pointer) = (true, time + AWAKE, f64::NEG_INFINITY, None);
        ctx.request_repaint()
    }
    pub fn close_visual(&mut self, ctx: &mut Context) {
        if std::mem::take(&mut self.v.visual.open) {
            self.v.fullscreen = self.v.visual.full_before;
            self.v.seek = None;
            ctx.request_repaint()
        }
    }
    pub fn toggle_visual(&mut self, ctx: &mut Context) {
        if self.v.visual.open { self.close_visual(ctx) } else { self.open_visual(ctx) }
    }
    pub fn scene(&self) -> Scene {
        self.extra.visual.scene.unwrap_or(Scene::usual(css::skin()))
    }
    pub fn pick_visual(&mut self, ctx: &mut Context, pick: Pick) {
        match pick {
            Pick::Next => self.extra.visual.scene = Some(self.scene().next()),
            Pick::Scene(s) => self.extra.visual.scene = Some(s),
            Pick::Roam => {
                self.extra.visual.roams ^= true;
                self.v.visual.since = ctx.time
            }
        }
        self.save();
        ctx.request_repaint()
    }
    /// The keys of the visualizer. Those of the page behind it would do something that nobody sees.
    pub fn visual_keys(&mut self, ctx: &mut Context) {
        use shortcuts::Action::*;
        if !ctx.input.keys.is_empty() {
            self.v.visual.awake = self.v.visual.awake.max(ctx.time + 1.4)
        }
        if ctx.input.take_key(Key::Char('n')) || ctx.input.take_key(Key::Char('N')) {
            self.pick_visual(ctx, Pick::Next)
        }
        self.pressed_among(ctx, |a| {
            matches!(a, Play | Previous | Next | SeekBack | SeekAhead | Louder | Quieter | Mute | Shuffle | Repeat | Like | SingAlong | Lyrics | FullScreen | Visualizer)
        })
    }
    pub fn visual_words(&mut self) {
        self.extra.visual.words ^= true;
        self.save()
    }
    pub fn visual_full(&mut self) {
        self.v.fullscreen ^= true;
        self.v.fullscreen_once = false
    }
    /// What is heard since the last picture, from here or from how Spotify has drawn the song.
    fn visual_hears(&mut self, time: f64) -> Option<Tones> {
        let a = self.audio.clone();
        let on = a.is_playing();
        let away = self.remote_target().is_some();
        let speaks = a.now_playing.as_ref().is_some_and(|t| t.narration.is_some());
        let grid = a.now_playing.as_ref().filter(|_| away && on && !speaks).and_then(|t| self.grid(&t.uri));
        let v = &mut self.v.visual;
        let heard = if away {
            let levels = grid.and_then(|g| beat::drawn(&g.wave, a.position_ms, a.duration_ms));
            v.deaf = on && levels.is_none();
            levels.map(|l| v.flow.drawn(l))
        } else if speaks {
            v.deaf = false;
            on.then(|| v.flow.drawn([0.5, 0.85, 1., 0.8, 0.45].map(|k| k * a.dj_level.clamp(0., 1.))))
        } else {
            v.deaf = false;
            v.scope.get_or_insert_default().read(self.player.equalizer(), Instant::now())
        };
        if heard.is_some() {
            v.heard = time
        }
        // Between two buffers of the output the last sound goes on.
        heard.or_else(|| (on && !v.deaf && time - v.heard < GAP).then_some(Tones { tones: v.flow.raw, hit: 0. }))
    }
    /// Paints the next picture, if it would be another one.
    fn visual_picture(&mut self, ctx: &mut Context) {
        let time = ctx.time;
        let song = self.audio.now_playing.clone();
        let uri = song.as_ref().map(|t| t.uri.clone()).unwrap_or_default();
        if self.v.visual.song != uri {
            // The first one is told by the controls.
            self.v.visual.told = if self.v.visual.painted > 0 { time } else { f64::NEG_INFINITY };
            self.v.visual.song = uri
        }
        let on = self.audio.is_playing();
        let gently = ctx.theme.reduce_motion;
        let heard = self.visual_hears(time);
        // Another picture by itself, with a bar of the song.
        if self.extra.visual.roams && on && self.v.menu.is_none() {
            let grid = song.as_ref().and_then(|t| self.grid(&t.uri)).filter(|g| g.beats.iter().any(|b| b.1));
            let bar = grid.map(|g| bars(&g, self.audio.position_ms));
            let v = &mut self.v.visual;
            let begins = bar.map(|b| b != v.bar);
            v.bar = bar.unwrap_or(0);
            if moves_on(time - v.since, begins, heard.map_or(0., |h| h.hit)) {
                self.pick_visual(ctx, Pick::Next)
            }
        }
        let (scene, skin) = (self.scene(), css::skin());
        // Nothing else asks for the cover while the controls are away.
        if let Some(t) = &song {
            self.art.picture(ctx, &self.jobs, &t.art, 48., self.extra.artwork);
        }
        let art = song.as_ref().and_then(|t| self.art.palette(&t.art)).map(lit);
        // Until it is there the colors of the last song stay.
        let waits = song.as_ref().is_some_and(|t| !t.art.sources.is_empty());
        let to = art.or(self.v.visual.colors.filter(|_| waits)).unwrap_or_else(|| lit([0x7a5cff, 0x2f9bd8, 0xd85c9c]));
        let v = &mut self.v.visual;
        let dt = (time - v.at).clamp(0., 0.1) as f32;
        v.at = time;
        v.flow.step(heard, on && !v.deaf, dt, skin, gently);
        let mut same = v.flow.still();
        match &mut v.colors {
            // A new song brings its colors in slowly.
            Some(now) if *now != to => {
                same = false;
                for (c, to) in now.iter_mut().zip(to) {
                    *c = c.lerp(to, way(dt, if gently { 0.12 } else { 0.55 }));
                    if (c.r - to.r).abs().max((c.g - to.g).abs()).max((c.b - to.b).abs()) < 0.004 {
                        *c = to
                    }
                }
            }
            Some(_) => (),
            none => *none = Some(to),
        }
        if v.scene != Some(scene) {
            v.since = if v.scene.is_some() { time } else { f64::NEG_INFINITY };
            v.scene = Some(scene)
        }
        // One picture goes over into the next: cut in the flat version, melting in the others.
        let length = if gently { 0.3 } else { match skin { Skin::Spotify => 0.16, Skin::Glass => 0.9, Skin::Apple => 1.5 } };
        let age = ((time - v.since) / length).clamp(0., 1.) as f32;
        same &= age >= 1.;
        let weak = ctx.quality == Quality::Low || self.extra.eco;
        let size = pixels(ctx.screen.size() * ctx.pixels_per_point, scene, weak);
        if same && v.size == size && v.image.is_some() {
            return;
        }
        // The ink lives from what was there before.
        let blend = if scene == Scene::Ink || age >= 1. { 1. } else { (age * age).max(0.03) };
        let colors = v.colors.unwrap_or(to);
        let wide = size.0 as f32 / size.1 as f32;
        let [low, mid, high] = v.flow.parts();
        let look = match skin { Skin::Glass => 0., Skin::Spotify => 1., Skin::Apple => 2. };
        let rgb = |c: Color| [c.r, c.g, c.b, 1.];
        let dark = ground(colors[0], skin);
        let mut data = vec![
            [size.0 as f32, size.1 as f32, wide, blend],
            [v.flow.travel[0], v.flow.travel[1], v.flow.travel[2], if gently { 0. } else { dt }],
            [low, mid, high, v.flow.hit],
            [(low + mid + high) / 3., look, v.flow.phase, ROWS as f32],
            rgb(colors[0]),
            rgb(colors[1]),
            rgb(colors[2]),
            // With the height at which something can stand without the controls being in front of it.
            [dark.r, dark.g, dark.b, (1. - 142. / ctx.screen.height()).clamp(0.6, 0.84)],
        ];
        data.extend(packed(&v.flow.tones));
        data.extend(packed(&v.flow.tops));
        match scene {
            Scene::Drops => data.extend(drops(&v.flow, wide)),
            Scene::Ridges => v.flow.rows.iter().for_each(|r| data.extend(packed(r))),
            _ => (),
        }
        v.image = ctx.paint_image(v.image, size, scene.shader(), data);
        v.size = size;
        v.painted += 1;
        if !same {
            ctx.request_repaint_after(if weak { SLOW_STEP } else { STEP })
        } else if v.image.is_none() {
            ctx.request_repaint_after(Duration::from_millis(500))
        }
    }
    /// How far it is open. The page below it is not drawn while it covers all of it.
    pub fn visual_way(&mut self, ctx: &mut Context) {
        let v = &mut self.v.visual;
        let id = Id::new("visual");
        if !v.open && v.t <= 0. {
            return;
        }
        let pace = match css::skin() {
            Skin::Glass => Tuning::new(0.46, 0.92),
            Skin::Spotify => Tuning::new(0.22, 1.),
            Skin::Apple => Tuning::new(0.5, 1.),
        };
        if v.t <= 0. {
            ctx.set(id, Spring::new(0.))
        }
        v.t = ctx.animate_bool(id, v.open, pace).clamp(0., 1.);
        if v.open {
            // Zero is for closed.
            v.t = v.t.max(1e-4)
        } else if v.t < 0.002 {
            if let Some(id) = v.image.take() {
                ctx.remove_image(id)
            }
            ctx.set_retention(Duration::from_secs(300));
            *v = Visual::default();
            ctx.request_repaint()
        }
    }
    /// The visualizer over everything but menus and messages.
    pub fn visual(&mut self, ctx: &mut Context) {
        let t = self.v.visual.t;
        if t <= 0. {
            return;
        }
        self.visual_picture(ctx);
        self.visual_wakes(ctx);
        let light = ctx.set_negative(false);
        let s = ctx.screen;
        let id = Id::new("visual");
        let layer = ctx.layer(id, Order::Modal);
        ctx.interact(id.with("behind"), s, Rect::EVERYTHING, layer, Sense::Click);
        // Glass at the edge of the window looks further than that.
        const FAR: f32 = 64.;
        let whole = s.expand(FAR);
        let (at, corner, alpha) = match css::skin() {
            // It grows out of the button like a drop.
            Skin::Glass if !ctx.theme.reduce_motion => {
                let from = self.v.visual.from;
                (from.lerp(&whole, t), lerp(lerp(from.height().min(from.width()) * 0.5, 40., (t * 2.).min(1.)), 0., smoothstep(0.86, 1., t)), smoothstep(0., 0.25, t))
            }
            // It comes a little closer.
            Skin::Apple if !ctx.theme.reduce_motion => (whole.expand2(s.size() * 0.05 * (1. - t)), 0., t),
            _ => (whole, 0., t),
        };
        let uv = Rect { min: vec2(-FAR / s.width(), -FAR / s.height()), max: vec2(1. + FAR / s.width(), 1. + FAR / s.height()) };
        let words = self.visual_verse();
        let dim = ctx.animate_bool(id.with("dim"), words.is_some(), Tuning::SMOOTH).clamp(0., 1.);
        let mut p = ctx.painter(layer, whole);
        match self.v.visual.image {
            Some(image) => p.image(at, corner, image, uv, Color::white(alpha)),
            // Without a graphics card there are the tones as they are.
            None => {
                let colors = self.v.visual.colors.unwrap_or([ACCENT; 3]);
                p.fill(at, corner, ground(colors[0], css::skin()).fade(alpha));
                let each = s.width() * 0.92 / TONES as f32;
                for (n, tone) in self.v.visual.flow.tones.iter().enumerate() {
                    let tall = (s.height() * 0.6 * tone).max(each * 0.4);
                    let c = colors[(n * 3 / TONES).min(2)];
                    p.fill(rect(s.left() + s.width() * 0.04 + n as f32 * each, s.top() + s.height() * 0.82 - tall, each * 0.7, tall), each * 0.2, c.fade(alpha))
                }
            }
        }
        if dim > 0.001 {
            p.fill(at, corner, Color::black(0.52 * dim * alpha))
        }
        drop(p);
        Ui::new(ctx, layer, id, s).in_rect("all", s, |ui| {
            ui.opacity = smoothstep(0.80, 1., t);
            if let Some(song) = &words {
                let place = Rect { min: vec2(s.left() + s.width() * 0.10, s.top() + 60.), max: vec2(s.right() - s.width() * 0.10, s.bottom() - 124.) };
                let opacity = ui.opacity;
                ui.opacity *= dim;
                self.verse(ui, place, song, self.audio.position_ms, true);
                ui.opacity = opacity
            }
            self.visual_controls(ui, s)
        });
        ctx.set_negative(light);
        if self.v.visual.at_rest && self.v.visual.open && self.v.menu.is_none() {
            ctx.cursor = Cursor::Hidden
        }
    }
    /// The song whose lyrics are to be on the picture, once they are there. Without any the picture stays as it is.
    fn visual_verse(&mut self) -> Option<Track> {
        let song = self.audio.now_playing.clone().filter(|t| self.extra.visual.words && t.uri.starts_with("spotify:track:"))?;
        let key = Route::Lyrics(song.uri.clone());
        self.ensure(&key);
        match self.pages.get(&key).map(|p| &**p) {
            Some(Page::Lyrics(l)) if !l.lines.is_empty() => Some(song),
            _ => None,
        }
    }
    /// The controls are there while the pointer moves, is on them, or a menu is open.
    fn visual_wakes(&mut self, ctx: &mut Context) {
        let i = &ctx.input;
        let now = i.pointer;
        let busy = self.v.menu.is_some() || self.v.seek.is_some() || ctx.any_active() || ctx.key_focus().is_some();
        let over = now.is_some_and(|p| visual_dock(ctx.screen).contains(p));
        let v = &mut self.v.visual;
        let moved = match (v.pointer, now) {
            (Some(a), Some(b)) => (a - b).length() > 1.5,
            // Where it is when it opens does not count.
            (None, _) => false,
            (_, None) => false,
        };
        if moved || i.pressed || busy || over && !v.at_rest {
            v.awake = v.awake.max(ctx.time + AWAKE)
        }
        if moved || v.pointer.is_none() || now.is_none() {
            v.pointer = now
        }
        v.at_rest = ctx.time >= v.awake;
        if !v.at_rest {
            ctx.request_repaint_after(Duration::from_secs_f64((v.awake - ctx.time).max(0.01)))
        }
    }
    fn visual_controls(&mut self, ui: &mut Ui, s: Rect) {
        let seen = ui.ctx.animate_bool(ui.make_id("seen"), !self.v.visual.at_rest, if css::spotify() { Tuning::new(0.18, 1.) } else { Tuning::SMOOTH }).clamp(0., 1.);
        let opacity = ui.opacity;
        let song = self.audio.now_playing.clone();
        // A new song says its name, which is all there is to read then.
        let age = ui.ctx.time - self.v.visual.told;
        if let Some(t) = song.as_ref().filter(|_| age < TOLD) {
            let told = (smoothstep(0.2, 0.9, age as f32) * smoothstep(TOLD as f32, TOLD as f32 - 0.8, age as f32) * (1. - seen)).clamp(0., 1.);
            if told > 0.004 {
                ui.opacity = opacity * told;
                let rise = if ui.ctx.theme.reduce_motion { 0. } else { 10. * (1. - smoothstep(0.2, 0.9, age as f32)) };
                let a = rect(s.left() + 40., s.bottom() - 104. + rise, (s.width() - 80.).min(900.), 72.);
                let title = if t.title.is_empty() { tr("Untitled") } else { item_title(&t.uri, &t.title) };
                let l = clamp(ui, title, 30., Weight::Bold, a.width(), 1);
                for (by, c) in [(1.5, Color::black(0.35)), (0., WHITE)] {
                    ui.painter().text(vec2(a.left(), (a.top() + by).round()), &l, c)
                }
                text(ui, sub(a, 0., 42., a.width(), 24.), i18n::label(&t.artist_names), 17., Weight::Medium, Color::white(0.82));
                ui.opacity = opacity
            }
            ui.ctx.request_repaint_after(Duration::from_millis(33))
        }
        if seen < 0.004 {
            return;
        }
        ui.opacity = opacity * seen;
        self.visual_leave(ui, s, seen);
        let a = visual_dock(s);
        let flat = css::spotify();
        if flat {
            let low = Rect { min: vec2(s.left(), s.bottom() - 220.), max: s.max };
            ui.painter().gradient(low.expand(1.), 0., Color::black(0.), Color::black(0.82), vec2(0., 1.))
        } else {
            let mat = Material { dark_range: (0.08, 0.30), shadow: 0.14, ..ui.ctx.theme.regular };
            let mut g = Glass::new(a.translate(vec2(0., if ui.ctx.theme.reduce_motion { 0. } else { 14. * (1. - seen) })), Corner::Radius(if css::apple() { 22. } else { 26. }), mat).presence(seen * opacity);
            ui.ctx.prepare_glass(ui.make_id("dock"), &mut g, false);
            ui.painter().glass(&g)
        }
        if self.v.visual.deaf {
            let line = rect(a.left(), a.top() - 34., a.width(), 22.);
            center(ui, line, tr("Rustify cannot hear this device, so the picture stays calm."), 13., Weight::Medium, Color::white(0.85))
        }
        let inner = if flat { sub(a, 8., 0., a.width() - 16., a.height()) } else { sub(a, 16., 0., a.width() - 32., a.height()) };
        self.visual_song(ui, inner, song.as_ref());
        self.visual_tools(ui, inner);
        if song.as_ref().is_some_and(|t| t.narration.is_none()) {
            self.visual_seek(ui, inner)
        }
        ui.opacity = opacity
    }
    /// The way out, where the big player of this version has it.
    fn visual_leave(&mut self, ui: &mut Ui, s: Rect, seen: f32) {
        let label = tr("Close visualizer");
        let pressed = if css::apple() {
            let x = if self.v.whole_screen || chrome::own_frame() { s.left() + 14. } else { s.left() + 80. };
            let a = rect(x, s.top() + 14., 32., 32.);
            apple::stage_glass(ui, "leave-glass", a, Material { dark_range: (0.08, 0.30), shadow: 0.12, ..ui.ctx.theme.regular }, seen);
            apple::glyph(ui, "leave", a.center(), 14., Icon::Close, label, 0.88, false).clicked()
        } else {
            let top = if self.v.whole_screen { 16. } else { chrome::top_inset(42.) };
            let a = rect(s.left() + 18., s.top() + top, 40., 40.);
            ui.painter().fill(a, Corner::Capsule, Color::black(0.30));
            icon(ui, "leave", a, Icon::Close, label, false)
        };
        if pressed {
            self.close_visual(ui.ctx)
        }
    }
    fn visual_song(&mut self, ui: &mut Ui, a: Rect, song: Option<&Track>) {
        let room = (a.width() * 0.5 - 92.).max(60.);
        let art = sub(a, 0., 14., 48., 48.);
        let Some(t) = song else {
            return text(ui, sub(a, 0., 14., room, 48.), tr("Nothing playing"), 14.5, Weight::Semibold, WHITE);
        };
        self.now_cover(ui, art);
        let title = if t.title.is_empty() { tr("Untitled") } else { item_title(&t.uri, &t.title) };
        text(ui, sub(a, 60., 18., room - 60., 20.), title, 14.5, Weight::Semibold, WHITE);
        text(ui, sub(a, 60., 39., room - 60., 18.), i18n::label(&t.artist_names), 13., Weight::Regular, Color::white(0.72))
    }
    fn visual_tools(&mut self, ui: &mut Ui, a: Rect) {
        let mid = vec2(a.center().x, a.top() + 38.);
        let audio = self.audio.clone();
        let speaks = audio.now_playing.as_ref().is_some_and(rustify_player::is_speech);
        if css::apple() {
            self.transport_apple(ui, [mid, mid - vec2(56., 0.), mid, mid + vec2(56., 0.), mid, mid], [34., 27., 0.], 0.92)
        } else {
            if play_in(ui, "play", Rect::from_center_size(mid, Vec2::splat(44.)), audio.is_playing(), audio.audio_loading, true) {
                self.toggle()
            }
            let flat = css::spotify();
            for (dx, i, label, step) in [(-50f32, if flat { Icon::SkipBack } else { Icon::Backward }, tr("Previous"), -1), (50., if flat { Icon::SkipForward } else { Icon::Forward }, tr("Next"), 1)] {
                if !(speaks && step < 0) && icon(ui, ("skip", step), Rect::from_center_size(mid + vec2(dx, 0.), Vec2::splat(38.)), i, label, false) {
                    self.skip(step as i8)
                }
            }
        }
        let full = self.v.fullscreen;
        let tools = [
            ("pictures", Icon::Photo, tr("Style"), matches!(self.v.menu, Some(Menu::Pictures))),
            ("words", if css::apple() { Icon::Quote } else { Icon::Lyrics }, tr("Lyrics"), self.extra.visual.words),
            ("full", if full { Icon::ArrowsIn } else { Icon::ArrowsOut }, if full { tr("Leave full screen") } else { tr("Full screen") }, false),
        ];
        for (n, (key, i, label, on)) in tools.into_iter().enumerate() {
            let b = Rect::from_center_size(vec2(a.right() - 18. - (2 - n) as f32 * 40., mid.y), Vec2::splat(36.));
            let pressed = if css::apple() { apple::glyph(ui, key, b.center(), 18., i, label, 0.88, on).clicked() } else { icon(ui, key, b, i, label, on) };
            match key {
                _ if !pressed => (),
                "pictures" => self.popup_from(ui.ctx, Menu::Pictures, Some(b)),
                "words" => self.visual_words(),
                _ => self.visual_full(),
            }
        }
    }
    fn visual_seek(&mut self, ui: &mut Ui, a: Rect) {
        if !css::apple() {
            return self.progress(ui, sub(a, -4., 66., a.width() + 8., 32.));
        }
        let now = self.seek_apple(ui, sub(a, 46., 76., a.width() - 92., 16.), 5.);
        let duration = self.audio.duration_ms;
        let past = (duration as f32 * now) as u64;
        text(ui, sub(a, 0., 76., 44., 16.), &format_ms(past), 11., Weight::Medium, Color::white(0.72));
        let line = sub(a, 46., 76., a.width() - 92., 16.);
        let seen = self.stretch_bar(ui, Rect::from_center_size(line.center(), vec2(line.width(), lerp(5., 10., self.v.wave.shown()))), line.right());
        let left = self.left_label(past);
        right(ui, sub(a, a.width() - 44., 76., 44., 16.), &left, stretch::label_size(&left, 11.), Weight::Medium, Color::white(0.72 * seen))
    }
}
/// Where the controls are in a window of this size.
fn visual_dock(s: Rect) -> Rect {
    if css::spotify() {
        return rect(s.left() + 16., s.bottom() - 112., s.width() - 32., 104.);
    }
    let w = (s.width() - 32.).min(820.);
    rect(s.center().x - w * 0.5, s.bottom() - 124., w, 106.)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loud(level: f32) -> Option<Tones> {
        Some(Tones { tones: [level; TONES], hit: level })
    }
    #[test]
    fn it_comes_to_rest_in_a_pause_and_then_paints_nothing() {
        for skin in [Skin::Glass, Skin::Spotify, Skin::Apple] {
            let mut s = Flow::default();
            assert!(s.still(), "nothing was heard yet");
            for _ in 0..60 {
                s.step(loud(0.8), true, 1. / 60., skin, false)
            }
            assert!(s.tones[20] > 0.7 && s.speed > 0.9 && s.rows[1][5] > 0.3 && !s.still());
            let (before, mut frames) = (s.travel[0], 0);
            while !s.still() {
                s.step(None, false, 1. / 60., skin, false);
                frames += 1
            }
            assert!((60..420).contains(&frames), "{skin:?} takes {frames} pictures");
            assert!(s.travel[0] - before < 1.2, "it slows down");
            let row = s.rows[0];
            s.step(None, false, 1., skin, false);
            assert!(s.still() && s.rows[0] == row, "and stays as it is")
        }
    }
    #[test]
    fn who_wants_less_motion_gets_a_picture_that_only_breathes() {
        let mut s = Flow::default();
        let from = s.travel;
        let mut most = 0f32;
        for n in 0..240 {
            let before = s.tones[4];
            s.step(loud(if n % 30 < 4 { 1. } else { 0. }), true, 1. / 60., Skin::Glass, true);
            most = most.max((s.tones[4] - before).abs())
        }
        assert!(most < 0.04, "a drum makes a step of {most}");
        assert_eq!((s.travel, s.hit, s.phase), (from, 0., 0.))
    }
    #[test]
    fn the_colors_are_those_of_the_cover() {
        let of = |f: &dyn Fn(u32, u32) -> [u8; 3]| {
            let all: Vec<u8> = (0..64u32).flat_map(|y| (0..64u32).map(move |x| (x, y))).flat_map(|(x, y)| { let [r, g, b] = f(x, y); [r, g, b, 255] }).collect();
            palette(64, 64, &all)
        };
        let hue = |c: u32| { let c = Color::hex(c); c.to_hsv().0 };
        let three = of(&|x, _| if x < 36 { [200, 40, 40] } else if x < 54 { [40, 80, 210] } else { [240, 200, 60] });
        assert!(hue(three[0]) < 0.03 && (0.58..0.66).contains(&hue(three[1])) || (0.11..0.16).contains(&hue(three[1])), "{three:06x?}");
        assert!(three[0] != three[1] && three[1] != three[2] && three[0] != three[2]);
        // One color has neighbors, and none has no made up ones.
        let one = of(&|_, _| [30, 120, 60]);
        assert!(one[0] != one[1] && one[1] != one[2] && one.iter().all(|c| (hue(*c) - hue(one[0])).abs() < 0.12), "{one:06x?}");
        for c in of(&|x, _| [x as u8 * 3; 3]) {
            let c = Color::hex(c);
            assert!(c.to_hsv().1 < 0.05, "a grey cover stays grey")
        }
        assert_eq!(palette(0, 0, &[]), [0x8a8a8a; 3]);
        for c in lit([0x000000, 0xffffff, 0x101060]) {
            assert!((0.4..0.96).contains(&c.to_hsv().2), "{c:?}")
        }
    }
    #[test]
    fn a_picture_is_no_larger_than_it_needs_to_be() {
        assert_eq!(pixels(vec2(1340., 844.), Scene::Drops, false), (1340, 844));
        assert_eq!(pixels(vec2(3840., 2160.), Scene::Drops, false), (1600, 900));
        assert_eq!(pixels(vec2(3840., 2160.), Scene::Bars, false).1, 1600);
        assert_eq!(pixels(vec2(1920., 1080.), Scene::Silk, true), (960, 540));
        assert_eq!(pixels(vec2(0., 0.), Scene::Silk, true), (1, 1));
    }
    #[test]
    fn another_picture_comes_with_a_bar() {
        assert!(!moves_on(10., Some(true), 1.) && !moves_on(30., Some(false), 1.));
        assert!(moves_on(30., Some(true), 0.));
        assert!(moves_on(30., None, 0.9) && !moves_on(30., None, 0.2), "with a drum where the bars are not known");
        assert!(moves_on(41., None, 0.) && moves_on(41., Some(false), 0.));
        let grid = Grid { beats: (0..12).map(|n| (1000 + n * 500, n % 4 == 0)).collect(), wave: Vec::new() };
        assert_eq!((bars(&grid, 500), bars(&grid, 1000), bars(&grid, 2999), bars(&grid, 3000)), (0, 1, 1, 2));
        let mut seen = vec![Scene::Drops];
        while seen.len() < 5 {
            seen.push(seen.last().unwrap().next())
        }
        assert_eq!((seen[..].to_vec(), seen[4].next()), (Scene::ALL.to_vec(), Scene::Drops));
    }
}
