//! Singing along: the voice of a song is turned down, in the menu of the key, by a switch in the menus of the player
//! or by its keys. It is only for now, as nobody wants to look for the voice of a song tomorrow.
use super::*;

/// While the slider moves, the decoder starts over no more often than this.
const PAUSE: Duration = Duration::from_millis(140);

#[derive(Default)]
pub struct Sing {
    /// How much of the voice is taken away: 0 nothing, 1 all of it.
    off: f32,
    /// What the player was told last, and when.
    sent: f32,
    at: Option<Instant>,
    /// What the switch goes back to.
    last: Option<f32>,
}
impl Sing {
    /// What the player is to be told now, if there is something new.
    fn due(&mut self, held: bool, now: Instant) -> Option<f32> {
        let early = held && self.at.is_some_and(|at| now.duration_since(at) < PAUSE);
        if self.off == self.sent || early {
            return None;
        }
        (self.sent, self.at) = (self.off, Some(now));
        Some(1. - self.off)
    }
    fn toggle(&mut self) {
        if self.off > 0. {
            self.last = Some(self.off);
            self.off = 0.
        } else {
            self.off = self.last.unwrap_or(1.)
        }
    }
}
pub fn percent(off: f32) -> String {
    format!("{}%", ((1. - off) * 100.).round())
}
/// So much higher the menu of the key gets, with the room between its rows.
pub const HEIGHT: f32 = 118.;

impl Desk {
    /// The voice of the song that plays here is turned down.
    pub fn sings(&self) -> bool {
        self.v.sing.off > 0. && self.movable().is_some()
    }
    pub fn toggle_voice(&mut self) {
        if self.movable().is_some() {
            self.v.sing.toggle();
            self.send_voice(false);
        }
    }
    /// Whether there is still something to tell.
    fn send_voice(&mut self, held: bool) -> bool {
        if let Some(voice) = self.v.sing.due(held, Instant::now()) {
            self.player.send(PlayerCommand::SetVoice(voice))
        }
        self.v.sing.off != self.v.sing.sent
    }
    /// The rows at the end of the menu of the key.
    pub fn voice_rows(&mut self, ui: &mut Ui) {
        let a = row(ui, 9.).shrink2(vec2(8., 0.));
        ui.painter().fill(rect(a.left(), a.center().y, a.width(), 1.), 0., Color::white(0.1));
        let a = row(ui, 40.).shrink2(vec2(8., 0.));
        let was = self.v.sing.off;
        if icon(ui, "voice-off", sub(a, -6., 4., 32., 32.), Icon::Mic, tr("Sing along"), was > 0.) {
            self.v.sing.toggle()
        }
        let label = tr("Voice");
        let words = ui.ctx.measure(label, 14., Weight::Medium).x.ceil().min(90.);
        text(ui, sub(a, 32., 0., words, 40.), label, 14., Weight::Medium, WHITE);
        let end = ui.ctx.measure("100%", 13., Weight::Medium).x.ceil() + 2.;
        let mut voice = 1. - self.v.sing.off;
        let x = 32. + words + 14.;
        let r = ui.in_rect("voice", sub(a, x, 4., a.width() - x - end - 12., 32.), |ui| {
            let width = ui.available_width();
            ui.add(Slider::new(&mut voice, 0.0..=1.).width(width).scale(0.59).tint(WHITE).track_color(Color::white(0.18)))
        });
        ui.ctx.access_label(r.id, label);
        if self.v.sing.off == was && (1. - voice - was).abs() > 1e-4 {
            self.v.sing.off = (1. - voice).clamp(0., 1.)
        }
        let on = self.v.sing.off > 0.;
        right(ui, sub(a, a.width() - end, 0., end, 40.), &percent(self.v.sing.off), 13., Weight::Medium, if on { accent_color() } else { muted_color() });
        let a = row(ui, 51.).shrink2(vec2(8., 0.));
        let stays = on && self.audio.one_sided;
        let hint = if stays { tr("This song is the same on both sides, so the voice cannot be taken out.") } else { tr("Takes away what both sides share: the voice, and some of what plays in the middle.") };
        let l = clamp(ui, hint, 12.5, Weight::Regular, a.width(), 3);
        ui.painter().text(vec2(a.left(), a.top()), &l, muted_color());
        if self.send_voice(r.held) {
            // Also when the pointer rests, the last place is heard.
            ui.ctx.request_repaint_after(PAUSE)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moving_slider_does_not_flood_the_player() {
        let (start, ms) = (Instant::now(), Duration::from_millis);
        let mut s = Sing::default();
        assert_eq!(s.due(false, start), None, "nothing changed");
        let mut told = Vec::new();
        for n in 1..=60 {
            s.off = n as f32 / 100.;
            told.extend(s.due(true, start + ms(n * 10)))
        }
        assert!(told.len() <= 5, "{told:?}");
        // Letting go tells the last one at once.
        assert!(s.due(false, start + ms(601)).is_some_and(|v| (v - 0.4).abs() < 1e-3));
        assert_eq!(s.due(false, start + ms(900)), None);
    }
    #[test]
    fn the_switch_goes_back_to_what_it_was() {
        let mut s = Sing::default();
        s.toggle();
        assert_eq!((s.off, percent(s.off)), (1., "0%".into()), "all of it at first");
        s.toggle();
        assert_eq!((s.off, percent(s.off)), (0., "100%".into()));
        s.off = 0.7;
        s.toggle();
        s.toggle();
        assert_eq!((s.off, percent(s.off)), (0.7, "30%".into()));
    }
}
