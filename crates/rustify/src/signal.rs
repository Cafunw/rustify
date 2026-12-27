//! What happens to the sound on its way from the file to the speaker: the switch that makes all songs equally loud,
//! a small light that tells at a glance what is left of the recording, and the list of steps behind it.
use super::*;
use rust_glass::widgets::popup::{popup, popup_shown, PopupFrom};
use rustify_player::{Crossfeed, EqEffect, Exclusive, Live};

const WIDTH: f32 = 330.;
const ROW: f32 = 30.;
/// How often to look at the volume of Windows, in seconds.
const VOLUME_AGAIN: f64 = 2.;

/// The colors are those of Roon, which people with good headphones know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Light {
    /// Every sample gets out as it is in the file.
    Lossless,
    /// It did, but for what the listener chose.
    Enhanced,
    /// Something on the way needed it to be changed.
    High,
    /// The file itself has left something out.
    Lossy,
}
impl Light {
    pub fn color(self) -> Color {
        Color::hex(match self {
            Self::Lossless => 0xa06bff,
            Self::Enhanced => 0x3f9bff,
            Self::High => 0x34c759,
            Self::Lossy => 0xf5c21b,
        })
    }
    fn title(self) -> &'static str {
        match self {
            Self::Lossless => tr("Lossless"),
            Self::Enhanced => tr("Enhanced"),
            Self::High => tr("High quality"),
            Self::Lossy => tr("Compressed source"),
        }
    }
}
/// What a step does to the samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    None,
    /// The listener wants it.
    Chosen,
    /// Nobody asked for it.
    Needed,
    Lossy,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Part {
    Source,
    Key,
    Voice,
    Speed,
    Rate,
    Channels,
    Transition,
    Level,
    Equalizer,
    Effect,
    Distance,
    Crossfeed,
    Balance,
    Headphones,
    Volume,
    Limiter,
    System,
    Output,
}
impl Part {
    /// Where its setting is found, by the name of it.
    fn setting(self) -> Option<&'static str> {
        match self {
            Self::Level => Some("Same loudness for all songs"),
            Self::Equalizer | Self::Effect | Self::Crossfeed | Self::Balance | Self::Headphones => Some("Equalizer"),
            _ => None,
        }
    }
}
struct Step {
    part: Part,
    label: String,
    value: String,
    change: Change,
}

/// What the system plays to the device, which is not always what it takes from a program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceFormat {
    pub rate: u32,
    pub bits: u32,
}
impl DeviceFormat {
    pub fn words(self) -> String {
        format!("{}, {}", khz(self.rate), tf("{bits}-bit", &[("bits", &self.bits.to_string())]))
    }
}

#[derive(Default)]
pub struct Shown {
    from: Option<PopupFrom>,
    /// It came out of a menu, so the light does not say where it is.
    elsewhere: bool,
    /// Of which output it was asked and when, and what the answer was.
    asked: Option<Option<String>>,
    asked_at: f64,
    pub device: Option<DeviceFormat>,
    /// What the system multiplies the sound by on its way there, where it tells.
    pub system: Option<f32>,
    opened: f64,
    /// Of the last song, for the moment in which the next one is not known yet.
    last: Option<Light>,
}

/// The names that only the desk knows.
struct Names<'a> {
    curve: &'a str,
    output: &'a str,
    crossfeed: &'a str,
    place: &'a str,
    balance: String,
    headphones: &'a str,
}
fn decibels(amp: f32) -> String {
    format!("{} dB", equalizer::signed(20. * amp.max(1e-6).log10()))
}
fn khz(rate: u32) -> String {
    format!("{} kHz", (rate as f32 / 100.).round() / 10.)
}

/// Every step in the order the sound takes. `out` is the rate and the channels of the output, and `system` what the
/// system multiplies the sound by where programs share it.
fn steps(audio: &PlayerState, live: &Live, out: (u32, u32), device: Option<DeviceFormat>, system: Option<f32>, names: Names) -> Vec<Step> {
    let Some(source) = audio.source.filter(|s| !s.codec.is_empty()) else { return Vec::new() };
    let mut list = Vec::with_capacity(8);
    let mut add = |part, label: &str, value: String, change| list.push(Step { part, label: label.to_owned(), value, change });
    let bits = |bits: u32| tf("{bits}-bit", &[("bits", &bits.to_string())]);

    let mut value = source.codec.to_owned();
    if source.bits > 0 {
        value = format!("{value}, {}", bits(source.bits))
    } else if let Some(rate) = audio.stream_format.and_then(|n| [96, 160, 320].get(n as usize)) {
        value = format!("{value}, {rate} kbps")
    }
    let from = if audio.stream_format == Some(100) { tr("Local file") } else { "Spotify" };
    add(Part::Source, from, format!("{value}, {}", khz(source.rate)), if source.lossless { Change::None } else { Change::Lossy });
    if live.shift != 0. {
        let shift = live.shift.round() as i8;
        let words = i18n::tn_with("{n} semitone", "{n} semitones", shift.unsigned_abs() as u64, &[("n", &transpose::signed(shift))]);
        add(Part::Key, tr("Key"), words, Change::Chosen)
    }
    if live.voice > 0. {
        add(Part::Voice, tr("Voice"), sing::percent(live.voice), Change::Chosen)
    }
    if (live.speed - 1.).abs() > 0.0005 {
        add(Part::Speed, tr("Speed"), format!("{:.2}×", live.speed), Change::Chosen)
    }
    if source.rate != out.0 {
        add(Part::Rate, tr("Sample rate"), tf("{from} → {to}", &[("from", &khz(source.rate)), ("to", &khz(out.0))]), Change::Needed)
    }
    if source.channels > out.1 {
        add(Part::Channels, tr("Channels"), tf("{from} → {to}", &[("from", &source.channels.to_string()), ("to", &out.1.to_string())]), Change::Needed)
    }
    if audio.level.is_some() {
        add(Part::Level, tr("Same loudness"), decibels(live.level), if (live.level - 1.).abs() > 0.001 { Change::Chosen } else { Change::None })
    }
    if audio.mixing {
        add(Part::Transition, tr("Transition"), tr("Two songs at once").to_owned(), Change::Chosen)
    }
    if live.bands > 0 || live.preamp != 0. {
        let value = if live.preamp == 0. { names.curve.to_owned() } else { format!("{}, {} dB", names.curve, equalizer::signed(live.preamp)) };
        add(Part::Equalizer, tr("Equalizer"), value, Change::Chosen)
    }
    if live.effect != EqEffect::None {
        add(Part::Effect, tr("Effect"), tr(live.effect.label()).to_owned(), Change::Chosen)
    }
    if live.distance > 0. {
        add(Part::Distance, tr("Distance"), names.place.to_owned(), Change::Chosen)
    }
    if live.crossfeed != Crossfeed::Off && out.1 == 2 {
        add(Part::Crossfeed, tr("Crossfeed"), names.crossfeed.to_owned(), Change::Chosen)
    }
    if live.sides != [1.; 2] && out.1 == 2 {
        add(Part::Balance, tr("Balance"), names.balance, Change::Chosen)
    }
    if live.filters > 0 {
        add(Part::Headphones, tr("Headphone correction"), names.headphones.to_owned(), Change::Chosen)
    }
    add(Part::Volume, tr("Volume"), format!("{:.0}%", live.volume * 100.), if live.volume == 1. { Change::None } else { Change::Needed });
    let works = live.limiter < -0.05;
    let value = if works { format!("{} dB", equalizer::signed(live.limiter)) } else { tr("Not active").to_owned() };
    add(Part::Limiter, tr("Limiter"), value, if works { Change::Needed } else { Change::None });
    let mut to = device.map_or(khz(out.0), DeviceFormat::words);
    // Without the mixer of the system the player does it.
    let own = match audio.exclusive {
        Some(Exclusive::Held { volume, .. }) => Some(volume),
        _ => None,
    };
    if let Some(volume) = own.or(system).filter(|v| *v != 1.) {
        add(Part::System, tr("Volume of Windows"), decibels(volume), Change::Needed)
    }
    if own.is_some() {
        to = format!("{to}, {}", tr("exclusive"))
    }
    // A float sample has more room than any of these files needs.
    let worse = device.is_some_and(|d| d.rate != out.0 || d.bits < source.bits);
    add(Part::Output, names.output, to, if worse { Change::Needed } else { Change::None });
    list
}
fn light(steps: &[Step]) -> Option<Light> {
    let any = |c| steps.iter().any(|s| s.change == c);
    // What the limiter does comes and goes with every beat, and only after something that is in the list too.
    let needed = steps.iter().any(|s| s.change == Change::Needed && s.part != Part::Limiter);
    (!steps.is_empty()).then(|| match () {
        _ if any(Change::Lossy) => Light::Lossy,
        _ if any(Change::Chosen) => Light::Enhanced,
        _ if needed => Light::High,
        _ => Light::Lossless,
    })
}
fn verdict(light: Light, steps: &[Step]) -> String {
    let named = |wanted: &[Change]| {
        let names = steps.iter().filter(|s| wanted.contains(&s.change) && s.part != Part::Limiter);
        names.map(|s| if s.part == Part::Output { tr("Output") } else { s.label.as_str() }).collect::<Vec<_>>().join(", ")
    };
    match light {
        Light::Lossless => tr("Every sample reaches the output the way it is in the file.").to_owned(),
        Light::Enhanced => tf("The file has every sample. This changes them on the way: {steps}.", &[("steps", &named(&[Change::Chosen, Change::Needed]))]),
        Light::High => tf("The file has every sample. This changes them on the way: {steps}.", &[("steps", &named(&[Change::Needed]))]),
        Light::Lossy => tr("To be smaller, the file leaves out what is hard to hear. No setting brings that back.").to_owned(),
    }
}

/// The light itself, with its glow.
fn draw_light(ui: &mut Ui, at: Vec2, size: f32, color: Color) {
    let round = |d: f32| Rect::from_center_size(at, Vec2::splat(d));
    let mut p = ui.painter();
    p.fill(round(size * 2.1), Corner::Capsule, color.fade(0.16));
    p.fill(round(size * 1.5), Corner::Capsule, color.fade(0.22));
    p.fill(round(size), Corner::Capsule, color);
}
/// `to`, or a color on the way there.
fn blend(ui: &mut Ui, id: Id, to: Color) -> Color {
    let tuning = if css::spotify() { Tuning::SNAP } else { motion::tune(motion::Move::Panel, Tuning::new(0.5, 1.)) };
    let mut part = |n: &str, v: f32| ui.ctx.animate(id.with(n), v, tuning).clamp(0., 1.);
    // The first one is just there.
    Color::rgb(part("r", to.r), part("g", to.g), part("b", to.b))
}

impl Desk {
    pub fn level_setting(&mut self, ui: &mut Ui) {
        if self.setting_switch(ui, tr("Same loudness for all songs"), self.extra.even_out) {
            self.extra.even_out ^= true;
            self.player.even_out(self.extra.even_out);
            self.save()
        }
        if self.v.settings_query.trim().is_empty() {
            let s = tr("Loud songs are turned down and quiet ones up, without clipping. An album played in its order keeps its own differences.");
            ui.styled_text(s, TextStyle::new(14.).wrap(ui.available_width()), muted_color());
        }
    }

    pub fn signal_id() -> Id {
        Id::new("signal-path")
    }
    /// Those that open from the bar. While one is, a press beside it only closes it.
    pub fn small_popups() -> [Id; 8] {
        [Self::sort_id(), Self::more_id(), Self::key_menu_id(), Self::signal_id(), Self::away_popup(), Self::reasons_id(), Self::speed_id(), Self::part_id()]
    }
    fn signal(&self) -> Vec<Step> {
        // What plays elsewhere takes another way, and nobody tells which.
        if self.plays_elsewhere() || self.audio.stream_format.is_none() {
            return Vec::new();
        }
        let eq = self.player.equalizer();
        let preset = EQ_PRESETS.get(self.extra.eq_preset).map_or(tr("Custom"), |p| tr(p.0));
        let output = self.extra.output.as_ref().and_then(|id| self.v.outputs.as_ref()?.iter().find(|o| o.0 == *id)).map(|o| o.1.as_str());
        let names = Names {
            curve: self.extra.eq_name.as_deref().unwrap_or(preset),
            output: output.unwrap_or(if self.extra.output.is_some() { tr("Selected output") } else { tr("System default") }),
            crossfeed: ears::name(eq.live().crossfeed),
            place: distance::name(eq.live().distance),
            balance: ears::side(self.extra.eq_balance),
            headphones: self.extra.eq_headphones.as_ref().map_or("", |h| h.name.as_str()),
        };
        steps(&self.audio, &eq.live(), (eq.sample_rate(), eq.channels()), self.exclusive_format().or(self.v.signal.device), self.v.signal.system, names)
    }
    /// The light for what plays here now.
    pub fn signal_light(&self) -> Option<Light> {
        light(&self.signal())
    }
    /// Asks the system what it plays to the device that has the music, for each of them once. How loud it does that
    /// is asked `again` now and then.
    fn ask_device(&mut self, now: f64, again: bool) {
        let output = self.local.sink.as_deref().map(str::to_owned).or_else(|| self.extra.output.clone());
        let known = self.v.signal.asked.as_ref() == Some(&output);
        if !again && known {
            return;
        }
        if !known {
            (self.v.signal.device, self.v.signal.system) = (None, None)
        }
        (self.v.signal.asked, self.v.signal.asked_at) = (Some(output.clone()), now);
        // Without a device there is nothing to ask for.
        if self.audio.audio_backend != "silent lab output" {
            self.jobs.device_format(output)
        }
    }
    pub fn took_device_format(&mut self, output: Option<String>, format: Option<DeviceFormat>, system: Option<f32>) {
        if self.v.signal.asked.as_ref() == Some(&output) {
            (self.v.signal.device, self.v.signal.system) = (format, system)
        }
    }
    fn toggle_signal(&mut self, ctx: &mut Context, from: Option<PopupFrom>) {
        self.v.signal.elsewhere = from.is_none();
        self.v.signal.from = Some(from.unwrap_or(self.v.more.into()));
        ctx.toggle_popup(Self::signal_id());
        if ctx.popup_open(Self::signal_id()) {
            self.v.signal.opened = ctx.time;
            self.ask_device(ctx.time, true);
            if self.extra.output.is_some() && self.v.outputs.is_none() {
                self.jobs.outputs()
            }
        }
    }
    /// Opens it from the button with the three dots.
    pub fn open_signal(&mut self, ctx: &mut Context) {
        self.toggle_signal(ctx, None)
    }

    /// The light and what plays, below the artists on the bar. A press shows the way of the sound.
    pub fn signal_line(&mut self, ui: &mut Ui, a: Rect, line: &str, size: f32) {
        // Nobody tells when the volume of Windows changes. It only matters for a file that has every sample.
        let whole = self.audio.is_playing() && self.audio.source.is_some_and(|s| s.lossless) && self.local.exclusive.is_none();
        self.ask_device(ui.ctx.time, cfg!(windows) && whole && ui.ctx.time - self.v.signal.asked_at > VOLUME_AGAIN);
        let Some(light) = self.signal_light() else {
            text(ui, a, line, size, Weight::Regular, MUTED);
            return;
        };
        let w = ui.ctx.measure(line, size, Weight::Regular).x.ceil().min((a.width() - 14.).max(0.));
        let press = sub(a, 0., 0., w + 18., a.height()).expand2(vec2(3., 1.));
        let label = format!("{}: {line}, {}", tr("Signal path"), light.title());
        let (r, hot) = hit(ui, "signal", press, &label);
        let open = ui.ctx.popup_open(Self::signal_id());
        if r.hovered && !open {
            tooltip(ui.ctx, r.id, press, tr("See what happens to the sound"))
        }
        self.v.signal.last = Some(light);
        self.signal_look(ui, a, line, size, hot.max(open as u8 as f32));
        let from = PopupFrom::Fill { rect: press, corner: Corner::Radius(5.) };
        if r.clicked() {
            self.toggle_signal(ui.ctx, Some(from))
        } else if !self.v.signal.elsewhere {
            self.v.signal.from = Some(from)
        }
    }
    /// Only draws it, for a song that comes or goes.
    pub fn signal_look(&self, ui: &mut Ui, a: Rect, line: &str, size: f32, hot: f32) {
        if self.is_cast() {
            return text(ui, a, line, size, Weight::Regular, MUTED);
        }
        let light = self.signal_light().or(self.v.signal.last).unwrap_or(Light::Lossy);
        let color = blend(ui, Id::new("signal-light"), light.color());
        draw_light(ui, vec2(a.left() + 4., a.center().y), 6. + hot, color);
        text(ui, sub(a, 13., 0., (a.width() - 13.).max(0.), a.height()), line, size, Weight::Regular, muted_color().lerp(WHITE, hot))
    }
    /// The button at the end of a line in the settings. Returns what is left of the line before it.
    pub fn signal_button(&mut self, ui: &mut Ui, a: Rect) -> Rect {
        let Some(light) = self.signal_light() else { return a };
        let label = tr("Signal path");
        let w = button_width(ui, label, 13., 26. + 14., 0.);
        let b = sub(a, a.width() - w, (a.height() - 28.) * 0.5, w, 28.);
        let (r, hot) = hit(ui, "signal-button", b, label);
        ui.painter().fill(b, Corner::Capsule, Color::white(0.08 + 0.08 * hot));
        let color = blend(ui, Id::new("signal-light"), light.color());
        draw_light(ui, vec2(b.left() + 15., b.center().y), 6.5, color);
        text(ui, sub(b, 26., 0., w - 36., 28.), label, 13., Weight::Medium, WHITE);
        if r.clicked() {
            self.toggle_signal(ui.ctx, Some(PopupFrom::Fill { rect: b, corner: Corner::Capsule }));
            // The bar would take it over.
            self.v.signal.elsewhere = true
        }
        Rect { max: vec2(b.left() - 12., a.bottom()), ..a }
    }

    pub fn signal_path(&mut self, ctx: &mut Context) {
        let id = Self::signal_id();
        let Some(from) = self.v.signal.from.filter(|_| popup_shown(ctx, id)) else { return };
        let steps = self.signal();
        let Some(light) = light(&steps) else {
            ctx.set_popup(id, false);
            return;
        };
        // The limiter and the gain move while it plays.
        if self.audio.is_playing() && ctx.popup_open(id) {
            ctx.request_repaint_after(Duration::from_millis(200))
        }
        let since = ctx.time - self.v.signal.opened;
        let still = self.extra.reduce;
        let mut goes = None;
        popup(ctx, id, from, WIDTH, |ui| {
            let a = row(ui, 32.).shrink2(vec2(8., 0.));
            let color = blend(ui, Id::new("signal-light"), light.color());
            draw_light(ui, vec2(a.left() + 7., a.center().y), 11., color);
            text(ui, sub(a, 24., 0., a.width() - 24., 32.), light.title(), 17., Weight::Bold, WHITE);
            let words = ui.layout_text(&verdict(light, &steps), &TextStyle::new(12.5).wrap(WIDTH - 32.));
            let a = row(ui, words.size.y + 10.).shrink2(vec2(8., 0.));
            ui.painter().text(a.min, &words, muted_color());

            let count = steps.len();
            let (gap, time, way) = match css::skin() {
                Skin::Glass => (0.035, 0.34, 10.),
                Skin::Spotify => (0.016, 0.12, 5.),
                Skin::Apple => (0.05, 0.45, 0.),
            };
            let shown = |n: f32| if still { 1. } else { (((since - 0.08) as f32 - n * gap) / time).clamp(0., 1.) };
            if shown(count as f32) < 1. {
                ui.ctx.request_repaint()
            }
            let (mut above, opacity) = (None::<(Vec2, Color)>, ui.opacity);
            for (n, step) in steps.iter().enumerate() {
                let t = shown(n as f32);
                // In glass a step swings a little past its place.
                let s = if css::skin() == Skin::Glass { 1. - (1. - t).powi(3) * (std::f32::consts::PI * t * 1.2).cos() } else { 1. - (1. - t).powi(2) };
                let a = row(ui, ROW).shrink2(vec2(8., 0.));
                let line = a.expand2(vec2(6., 0.));
                let setting = step.part.setting();
                let color = match step.change {
                    Change::None => Color::white(0.42),
                    Change::Chosen => Light::Enhanced.color(),
                    Change::Needed => Light::High.color(),
                    Change::Lossy => Light::Lossy.color(),
                };
                let mut hot = 0.;
                if let Some(setting) = setting {
                    let (r, h) = hit(ui, ("step", step.part), line, &format!("{}, {}", step.label, step.value));
                    hot = h;
                    ui.painter().fill(line, 8., Color::white(0.07 * h));
                    if r.clicked() {
                        goes = Some(setting)
                    }
                } else if let Some(n) = ui.access(ui.make_id(("step", step.part)), rust_glass::accessibility::Role::Label, line) {
                    n.label(format!("{}, {}", step.label, step.value));
                }
                ui.opacity = opacity * t;
                let dot = vec2(a.left() + 7., a.center().y);
                if let Some((from, c)) = above {
                    // The wire to this step, as far as the sound has got.
                    let to = vec2(dot.x, from.y + 6. + (dot.y - from.y - 12.) * s.min(1.));
                    ui.painter().line(vec2(dot.x, from.y + 6.), to, 1.5, c.lerp(color, 0.5).fade(0.55))
                }
                if step.change == Change::None {
                    ui.painter().fill(Rect::from_center_size(dot, Vec2::splat(5.)), Corner::Capsule, color)
                } else {
                    draw_light(ui, dot, 6.5, color)
                }
                above = Some((dot, color));
                let a = sub(a, 24. - way * (1. - s), 0., a.width() - 24., ROW);
                let left = (ui.ctx.measure(&step.label, 13.5, Weight::Medium).x + 12.).min(a.width() * 0.56);
                let l = clamp(ui, &step.label, 13.5, Weight::Medium, left - 4., 1);
                ui.painter().text(vec2(a.left(), (a.center().y - l.size.y * 0.5).round()), &l, WHITE);
                right(ui, sub(a, left, 0., a.width() - left, ROW), &step.value, 13., Weight::Regular, muted_color().lerp(WHITE, hot));
                ui.opacity = opacity
            }
            ui.space(4.)
        });
        if let Some(setting) = goes {
            ctx.set_popup(id, false);
            self.show_setting(tr(setting))
        }
    }
}

/// What the system plays to a device, `None` for the one it has chosen itself. It may take a moment.
#[cfg(windows)]
pub fn device_format(output: Option<&str>) -> Option<DeviceFormat> {
    use windows::core::{GUID, HSTRING};
    use windows::Win32::{Foundation::PROPERTYKEY, Media::Audio::*, System::Com::*, System::Variant::VT_BLOB};
    // PKEY_AudioEngine_DeviceFormat
    const FORMAT: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xf19f064d_082c_4e27_bc73_6882a1bb8e4c), pid: 0 };
    let id = output.and_then(|id| id.split_once(':')).map(|(_, id)| HSTRING::from(id));
    std::thread::spawn(move || unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
        let read = || {
            let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let chosen = id.as_ref().and_then(|id| all.GetDevice(id).ok()).filter(|d| d.GetState().is_ok_and(|s| s == DEVICE_STATE_ACTIVE));
            let device = chosen.or_else(|| all.GetDefaultAudioEndpoint(eRender, eConsole).ok())?;
            let value = device.OpenPropertyStore(STGM_READ).ok()?.GetValue(&FORMAT).ok()?;
            let raw = &value.Anonymous.Anonymous;
            if raw.vt != VT_BLOB || raw.Anonymous.blob.pBlobData.is_null() {
                return None;
            }
            let blob = raw.Anonymous.blob;
            wave_format(std::slice::from_raw_parts(blob.pBlobData, blob.cbSize as usize))
        };
        let format = read();
        CoUninitialize();
        format
    })
    .join()
    .ok()
    .flatten()
}
/// The other systems do not tell a program.
#[cfg(not(windows))]
pub fn device_format(_: Option<&str>) -> Option<DeviceFormat> {
    None
}
/// From a `WAVEFORMATEX`, with or without what comes after it.
#[cfg(any(windows, test))]
fn wave_format(b: &[u8]) -> Option<DeviceFormat> {
    let short = |at: usize| Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?));
    let rate = u32::from_le_bytes(b.get(4..8)?.try_into().ok()?);
    let mut bits = short(14)?;
    // 24 bits often travel in 32.
    if short(0)? == 0xfffe {
        bits = short(18).filter(|v| (1..=bits).contains(v)).unwrap_or(bits)
    }
    ((8_000..=768_000).contains(&rate) && (8..=64).contains(&bits)).then_some(DeviceFormat { rate, bits: bits.into() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustify_player::Source;

    fn song(codec: &'static str, lossless: bool, bits: u32, rate: u32) -> PlayerState {
        let source = Source { codec, lossless, bits, rate, channels: 2 };
        PlayerState { source: Some(source), stream_format: Some(if lossless { 22 } else { 2 }), ..Default::default() }
    }
    fn way(audio: &PlayerState, live: Live, out: (u32, u32), device: Option<DeviceFormat>) -> (Option<Light>, Vec<Step>) {
        shared(audio, live, out, device, None)
    }
    fn shared(audio: &PlayerState, live: Live, out: (u32, u32), device: Option<DeviceFormat>, system: Option<f32>) -> (Option<Light>, Vec<Step>) {
        let names = Names { curve: "Flat", output: "Speakers", crossfeed: "Light", place: "Next room", balance: "Left".into(), headphones: "Model" };
        let steps = steps(audio, &live, out, device, system, names);
        (light(&steps), steps)
    }
    #[test]
    fn the_light_says_what_became_of_the_samples() {
        let (hires, plain) = (song("FLAC", true, 24, 96_000), Live::default());
        let dac = |rate, bits| Some(DeviceFormat { rate, bits });
        let light = |audio: &PlayerState, live, out, device| way(audio, live, out, device).0.unwrap();
        assert_eq!(light(&hires, plain, (96_000, 2), dac(96_000, 24)), Light::Lossless);
        assert_eq!(light(&hires, plain, (96_000, 2), None), Light::Lossless);
        assert_eq!(light(&hires, plain, (96_000, 2), dac(96_000, 16)), Light::High, "the device has fewer bits");
        assert_eq!(light(&hires, plain, (48_000, 2), dac(48_000, 24)), Light::High, "another rate");
        assert_eq!(light(&hires, Live { volume: 0.5, ..plain }, (96_000, 2), None), Light::High);
        let windows = |v| shared(&hires, plain, (96_000, 2), dac(96_000, 24), Some(v));
        assert_eq!(windows(1.).0, Some(Light::Lossless));
        let (quiet, steps) = windows(0.5);
        assert_eq!((quiet, steps[steps.len() - 2].value.as_str()), (Some(Light::High), "−6 dB"), "Windows turns it down");
        for live in [Live { bands: 1, ..plain }, Live { shift: -2., ..plain }, Live { speed: 1.05, ..plain }, Live { effect: EqEffect::Echo, ..plain }, Live { sides: [1., 0.5], ..plain }] {
            assert_eq!(light(&hires, live, (48_000, 2), None), Light::Enhanced, "{live:?}")
        }
        assert_eq!(light(&hires, Live { limiter: -3., ..plain }, (96_000, 2), None), Light::Lossless, "it only follows what the others do");
        assert_eq!(light(&song("Ogg Vorbis", false, 0, 44_100), Live { bands: 3, ..plain }, (44_100, 2), None), Light::Lossy);
        let mut level = hires.clone();
        level.level = Some(-3.);
        assert_eq!(light(&level, Live { level: 0.7, ..plain }, (96_000, 2), None), Light::Enhanced);
        assert_eq!(light(&level, plain, (96_000, 2), None), Light::Lossless);
        // Speech of the DJ and what plays on another device say nothing.
        assert_eq!(way(&PlayerState::default(), plain, (48_000, 2), None).0, None);
        assert_eq!(way(&song("", false, 0, 24_000), plain, (48_000, 2), None).0, None);
    }
    #[test]
    fn the_steps_come_in_the_order_of_the_sound() {
        let mut audio = song("FLAC", true, 16, 44_100);
        (audio.level, audio.mixing) = (Some(-3.), true);
        let live = Live { level: 0.5, shift: 2., speed: 1.1, voice: 0.6, bands: 2, preamp: -3., effect: EqEffect::Echo, distance: 0.5, crossfeed: rustify_player::Crossfeed::Light, sides: [1., 0.5], filters: 8, volume: 0.5, limiter: -1.5 };
        let (light, steps) = way(&audio, live, (48_000, 2), Some(DeviceFormat { rate: 48_000, bits: 24 }));
        use Part::*;
        assert_eq!(steps.iter().map(|s| s.part).collect::<Vec<_>>(), [Source, Key, Voice, Speed, Rate, Level, Transition, Equalizer, Effect, Distance, Crossfeed, Balance, Headphones, Volume, Limiter, Output]);
        let value = |part| steps.iter().find(|s| s.part == part).unwrap().value.as_str();
        assert_eq!((value(Source), value(Rate), value(Level), value(Volume)), ("FLAC, 16-bit, 44.1 kHz", "44.1 kHz → 48 kHz", "−6 dB", "50%"));
        assert_eq!((value(Output), value(Equalizer), value(Limiter)), ("48 kHz, 24-bit", "Flat, −3 dB", "−1.5 dB"));
        let said = verdict(light.unwrap(), &steps);
        assert!(said.contains("Key, Voice, Speed, Sample rate") && !said.contains("Limiter") && said.ends_with("Volume.") && !said.contains("Speakers"), "{said}");
        audio.exclusive = Some(Exclusive::Held { rate: 48_000, bits: 24, volume: 0.5 });
        let steps = way(&audio, Live::default(), (48_000, 2), Some(DeviceFormat { rate: 48_000, bits: 24 })).1;
        let end: Vec<_> = steps[steps.len() - 2..].iter().map(|s| (s.part, s.value.as_str())).collect();
        assert_eq!(end, [(System, "−6 dB"), (Output, "48 kHz, 24-bit, exclusive")]);
        // One ear cannot hear two sides.
        assert!(way(&audio, live, (48_000, 1), None).1.iter().all(|s| s.part != Crossfeed && s.part != Balance));
        let ogg = way(&song("Ogg Vorbis", false, 0, 44_100), Live::default(), (44_100, 2), None).1;
        assert_eq!((ogg[0].value.as_str(), ogg.len()), ("Ogg Vorbis, 320 kbps, 44.1 kHz", 4));
    }
    #[test]
    fn the_format_of_a_device_is_read_from_its_bytes() {
        let wave = |tag: u16, rate: u32, bits: u16, valid: u16| [&tag.to_le_bytes()[..], &[2, 0], &rate.to_le_bytes(), &[0; 6], &bits.to_le_bytes(), &[22, 0], &valid.to_le_bytes(), &[0; 20]].concat();
        assert_eq!(wave_format(&wave(0xfffe, 96_000, 32, 24)), Some(DeviceFormat { rate: 96_000, bits: 24 }));
        assert_eq!(wave_format(&wave(0xfffe, 48_000, 16, 0)), Some(DeviceFormat { rate: 48_000, bits: 16 }));
        assert_eq!(wave_format(&wave(1, 44_100, 16, 99)[..18]), Some(DeviceFormat { rate: 44_100, bits: 16 }));
        assert_eq!([wave_format(&[]), wave_format(&[0; 40]), wave_format(&wave(1, 48_000, 16, 0)[..10])], [None; 3]);
    }
}
