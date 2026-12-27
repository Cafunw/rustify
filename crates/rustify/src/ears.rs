//! What each ear gets: crossfeed and balance, in the last rows of the card of the equalizer. The switch of the
//! equalizer leaves them alone, as they are about the headphones and the ears, not about the sound.
use super::*;
use rustify_player::Crossfeed;
use ui_kit::*;

/// So near to the middle the balance goes there by itself.
const MIDDLE: f32 = 0.05;

pub fn height(narrow: bool) -> f32 {
    if narrow { 152. } else { 90. }
}
fn name(kind: Crossfeed) -> &'static str {
    match kind {
        Crossfeed::Off => tr("Off"),
        Crossfeed::Light => tr("Light (Jan Meier)"),
        Crossfeed::Medium => tr("Medium (Chu Moy)"),
        Crossfeed::Strong => tr("Strong (Bauer)"),
    }
}
fn side(balance: f32) -> String {
    let percent = (balance.abs() * 100.).round().to_string();
    match balance {
        b if b < -0.004 => tf("Left {percent}%", &[("percent", &percent)]),
        b if b > 0.004 => tf("Right {percent}%", &[("percent", &percent)]),
        _ => tr("Middle").to_owned(),
    }
}

impl Desk {
    pub fn ears(&mut self, ui: &mut Ui, a: Rect, narrow: bool, held: &mut bool) {
        let w = a.width();
        ui.painter().fill(sub(a, 0., 0., w, 1.), 0., Color::white(0.08));
        let label = |ui: &mut Ui, a: Rect, s: &str| {
            let w = (ui.ctx.measure(s, 14., Weight::Semibold).x + 16.).ceil().max(60.);
            text(ui, sub(a, 0., 0., w, 36.), s, 14., Weight::Semibold, WHITE);
            w
        };
        if self.player.equalizer().channels() != 2 {
            let l = clamp(ui, tr("Crossfeed and balance need an output with two channels."), 12.5, Weight::Regular, w, 2);
            ui.painter().text(vec2(a.left(), a.top() + 14.), &l, muted_color());
            return;
        }
        let row = sub(a, 0., 12., if narrow { w } else { (w - 24.) * 0.5 }, 36.);
        let x = label(ui, row, tr("Crossfeed"));
        let mut kind = Crossfeed::from_index(self.extra.eq_crossfeed as usize) as usize;
        let names = Crossfeed::ALL.map(name);
        if equalizer::picker(ui, "eq-crossfeed", sub(row, x, 0., (row.width() - x).min(200.), 36.), &mut kind, &names) {
            self.extra.eq_crossfeed = kind as u8
        }
        let hint = tr("For headphones: each ear also hears a little of the other side, as in a room with speakers.");
        let l = clamp(ui, hint, 12.5, Weight::Regular, w, 2);
        let color = if kind > 0 { accent_color() } else { muted_color() };
        ui.painter().text(vec2(a.left(), a.top() + 56.), &l, color);

        let row = if narrow { sub(a, 0., 100., w, 36.) } else { sub(a, w - row.width(), 12., row.width(), 36.) };
        let x = label(ui, row, tr("Balance"));
        let mut value = self.extra.eq_balance;
        let said = side(value);
        let room = [side(-1.), side(1.), side(0.)].iter().map(|s| ui.ctx.measure(s, 13., Weight::Medium).x).fold(0., f32::max).ceil() + 2.;
        right(ui, sub(row, row.width() - room, 0., room, 36.), &said, 13., Weight::Medium, muted_color());
        let r = ui.in_rect("eq-balance", sub(row, x, 2., (row.width() - x - room - 12.).max(80.), 32.), |ui| {
            let width = ui.available_width();
            ui.add(Slider::new(&mut value, -1.0..=1.).width(width).scale(0.59).tint(WHITE).track_color(Color::white(0.18)).fill_from(0.))
        });
        ui.ctx.access_label(r.id, tr("Balance"));
        *held |= r.held;
        // A double click goes back to the middle, and stays there until the pointer lets go.
        let back = r.id.with("back");
        if r.double_clicked || !r.held {
            ui.ctx.set(back, r.double_clicked)
        }
        if r.held && (value.abs() < MIDDLE || ui.ctx.try_get(back).unwrap_or(false)) {
            value = 0.
        }
        if value != self.extra.eq_balance {
            self.extra.eq_balance = value
        }
    }
}
