//! What is seen once the device that the music came out of is gone: where the music stopped, and the ways to go on.
use super::*;
use rust_glass::geometry::{lerp, smoothstep};
use rust_glass::Painter;
use rustify_player::Gone;

/// The space at the edges of the card, and the height of its words and of its buttons.
const PAD: f32 = 16.;
const WORDS: f32 = 40.;
const BUTTON: f32 = 34.;
const GAP: f32 = 8.;
/// The drop that the button of the devices lets go of.
const DROP: f32 = 42.;

#[derive(Default)]
pub struct Unplugged {
    /// What the card tells, also while it leaves.
    told: Option<Arc<Gone>>,
    /// The listener has sent it away.
    closed: bool,
}

/// The way from the button to the open card: how far the drop has come, how far it has opened, and how much of its
/// words there is.
fn stages(t: f32) -> (f32, f32, f32) {
    match css::skin() {
        Skin::Glass => (smoothstep(0., 0.42, t), smoothstep(0.34, 0.9, t) + (t - 1.).max(0.) * 0.5, smoothstep(0.72, 1., t)),
        _ => (1., 1., smoothstep(0., 1., t)),
    }
}
/// The headphones, with a line through them that is drawn as `cut` goes from 0 to 1.
fn sign(p: &mut Painter<'_>, mid: Vec2, size: f32, c: Color, cut: f32) {
    p.icon(mid, size, Icon::Headphones, c.fade(lerp(1., 0.62, cut)));
    if cut > 0.01 {
        let half = size * 0.44;
        let from = mid + vec2(-half, half);
        p.line(from, from + vec2(2. * half, -2. * half) * cut, 2., c)
    }
}

impl Desk {
    /// The music goes on where it stopped, with the output that is there now.
    fn play_here(&mut self) {
        self.v.unplugged.closed = true;
        self.player.send(PlayerCommand::SetPaused(false))
    }
    pub fn set_plays_on(&mut self, on: bool) {
        self.extra.plays_on = on;
        self.player.send(PlayerCommand::GoOnElsewhere(on));
        self.save()
    }
    /// Whether the music stops when its output goes away, among the settings.
    pub fn unplugged_setting(&mut self, ui: &mut Ui) {
        if self.setting_switch(ui, tr("Pause when headphones disconnect"), !self.extra.plays_on) {
            self.set_plays_on(!self.extra.plays_on)
        }
        if self.v.settings_query.trim().is_empty() {
            ui.styled_text(tr("The music goes on by itself when they are connected again."), TextStyle::new(14.).wrap(ui.available_width()), muted_color());
        }
    }
    /// The card over the button for the devices, from the loss of one until the music goes on.
    pub fn unplugged_card(&mut self, ctx: &mut Context) {
        let button = std::mem::take(&mut self.v.devices_button);
        let gone = self.local.gone.clone().filter(|_| self.remote_target().is_none());
        if let Some(gone) = gone.as_ref().filter(|g| self.v.unplugged.told.as_ref().is_none_or(|old| !Arc::ptr_eq(old, g))) {
            self.v.unplugged = Unplugged { told: Some(gone.clone()), closed: false }
        }
        let on = gone.is_some() && !self.v.unplugged.closed;
        let tuning = match (css::skin(), on) {
            (Skin::Glass, true) => Tuning::new(0.62, 0.74),
            (Skin::Glass, false) => Tuning::new(0.44, 1.),
            (Skin::Spotify, _) => motion::SWIFT,
            (Skin::Apple, _) => Tuning::new(0.5, 1.),
        };
        let t = ctx.animate_bool(Id::new("unplugged"), on, tuning).max(0.);
        if t < 0.004 && !on {
            if gone.is_none() {
                self.v.unplugged = Default::default()
            }
            return;
        }
        let Some(told) = self.v.unplugged.told.clone() else { return };
        let title = tf("{device} disconnected", &[("device", &told.name)]);
        let place = tf("Paused at {time}", &[("time", &format_ms(told.position_ms))]);
        let (here, always) = (tr("Play here"), tr("Always keep playing"));
        let wide = |ctx: &mut Context, s: &str, icon: f32| (ctx.measure(s, 14., Weight::Semibold).x + 32. + icon).ceil();
        let (w1, w2) = (wide(ctx, here, 22.), wide(ctx, always, 0.));
        let most = (ctx.screen.width() - 24.).min(400.);
        // Long words get a line for each button.
        let stacked = w1 + GAP + w2 + 2. * PAD > most;
        let words = ctx.measure(&title, 15., Weight::Semibold).x.ceil();
        let w = (if stacked { w1.max(w2) } else { w1 + GAP + w2 } + 2. * PAD).max(words + 2. * PAD + 38. + 34.).clamp(270.min(most as i32) as f32, most);
        let h = PAD + WORDS + 12. + if stacked { 2. * BUTTON + GAP } else { BUTTON } + PAD;

        let screen = ctx.screen;
        // The visualizer lies over the bar and over everything else, so the card goes up to the corner and above it.
        let over = self.v.visual.way();
        let bar = if self.v.expanded || over >= 1. || !self.v.player_bar.is_positive() { None } else { Some(self.v.player_bar) };
        let anchor = if button.is_positive() { button } else { self.v.more };
        let spot = |bar: Option<Rect>| {
            let from = match bar {
                Some(bar) if anchor.is_positive() => vec2(anchor.center().x, bar.center().y),
                Some(bar) => bar.center(),
                None => vec2(screen.right() - 24. - w * 0.5, 0.),
            };
            let below = bar.is_none_or(|bar| bar.center().y < screen.center().y);
            let y = match bar {
                Some(bar) if below => bar.bottom() + 12.,
                Some(bar) => bar.top() - 12. - h,
                None => chrome::top_inset(42.) + 12.,
            };
            let x = (from.x - w * 0.5).clamp(screen.left() + 12., (screen.right() - 12. - w).max(screen.left() + 12.));
            (from, below, vec2(x.round(), y.round()))
        };
        let (from, below, at) = spot(bar);
        let at = if bar.is_some() && over > 0. { lerp2(at, spot(None).2, over) } else { at };
        let a = rect(at.x, at.y, w, h);

        let (goes, opens, seen) = stages(t);
        let side = if below { -1. } else { 1. };
        let slides = match css::skin() {
            Skin::Glass => 0.,
            Skin::Spotify => 22. * (1. - t),
            Skin::Apple => 5. * (1. - t),
        };
        let sign_at = vec2(a.left() + PAD + 13., a.top() + PAD + WORDS * 0.5);
        // The drop rises to where the signs of the card are, and the card opens out of it.
        let start = vec2(from.x.clamp(a.left() + DROP * 0.5, a.right() - DROP * 0.5), from.y);
        let way = vec2(lerp(start.x, sign_at.x, goes * goes), lerp(start.y, sign_at.y, goes));
        let drop = Rect::from_center_size(way, Vec2::splat(DROP * lerp(0.6, 1., goes)));
        let now = Rect { min: lerp2(drop.min, a.min, opens), max: lerp2(drop.max, a.max, opens) }.translate(vec2(0., slides * side));
        let round = if css::spotify() { 8. } else { lerp(drop.width() * 0.5, 24., opens.min(1.)) };
        let glass = if css::spotify() {
            Material { tint: Some(spotify::card_color().lerp(WHITE, 0.06)), shadow: 0.4, ..Material::REGULAR }
        } else {
            Material { dark_range: (0.06, 0.24), ..ctx.theme.thick }
        };
        let presence = if css::skin() == Skin::Glass { smoothstep(0., 0.2, t) } else { seen };
        let (mut close, mut play, mut stay) = (false, false, false);
        Panel::new("unplugged", now).padding(0.).corner(round).material(glass).presence(presence).order(if over > 0. { Order::Popup } else { Order::Popover }).show(ctx, |ui| {
            ui.enabled &= on;
            ui.clip = ui.clip.intersect(now);
            let a = a.translate(vec2(0., slides * side));
            let opacity = ui.opacity;
            let at = if css::skin() == Skin::Glass { vec2(lerp(way.x, sign_at.x, opens), lerp(way.y, sign_at.y, opens)) } else { sign_at + vec2(0., slides * side) };
            let cut = if css::spotify() { smoothstep(0.35, 1., t) } else { seen };
            sign(&mut ui.painter(), at, 25., text_color(), cut);
            ui.opacity = opacity * seen;
            let room = w - 2. * PAD - 38. - 34.;
            text_snug(ui, sub(a, PAD + 38., PAD, room, 22.), &title, 15., Weight::Semibold, text_color());
            text(ui, sub(a, PAD + 38., PAD + 21., room, 19.), &place, 13., Weight::Regular, muted_color());
            close = icon(ui, "unplugged-close", sub(a, w - PAD - 26., PAD - 5., 32., 32.), Icon::Close, tr("Close"), false);
            let y = PAD + WORDS + 12.;
            let (b1, b2) = if stacked {
                (sub(a, PAD, y, w - 2. * PAD, BUTTON), sub(a, PAD, y + BUTTON + GAP, w - 2. * PAD, BUTTON))
            } else {
                let first = w - 2. * PAD - GAP - w2;
                (sub(a, PAD, y, first, BUTTON), sub(a, PAD + first + GAP, y, w2, BUTTON))
            };
            play = pill(ui, "play-here", b1, here, Some(Icon::Play), true);
            stay = outline(ui, "play-always", b2, always)
        });
        if close {
            self.v.unplugged.closed = true;
            // Without the card nothing tells that the music may begin again by itself.
            self.player.send(PlayerCommand::SetPaused(true))
        }
        if stay {
            self.set_plays_on(true);
            ctx.toast(Some(Icon::Check), tr("The music goes on with the next output from now on"))
        }
        if play || stay {
            self.play_here()
        }
    }
}
fn lerp2(a: Vec2, b: Vec2, t: f32) -> Vec2 {
    vec2(lerp(a.x, b.x, t), lerp(a.y, b.y, t))
}
