//! Exclusive mode: the switch below the outputs that gives Rustify one of them for itself, what became of it, and
//! the ID by which the player hears of it. It belongs to the output it was turned on for.
use super::*;
use rustify_player::{Exclusive, Refusal};

/// How far the words are from the top of the card.
const TOP: f32 = 46.;
/// The least room for the outputs and the card below them. With less of it the card goes along with them.
const PINNED: f32 = 340.;

/// Whether this system can do it. The lab shows it everywhere.
pub fn offered() -> bool {
    #[cfg(feature = "lab")]
    if lab::fixture::active() {
        return true;
    }
    rustify_player::EXCLUSIVE
}
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Says {
    Off,
    Waits,
    Plays,
    No(Refusal),
}
const ALL: [Says; 7] = [
    Says::Off, Says::Waits, Says::Plays, Says::No(Refusal::InUse), Says::No(Refusal::Forbidden), Says::No(Refusal::NoFormat), Says::No(Refusal::Failed),
];
/// Why the music shares its output after all, and what can be done.
pub fn why(no: Refusal) -> &'static str {
    match no {
        Refusal::InUse => tr("Another program is using this output, so it stays shared for now."),
        Refusal::Forbidden => tr("Windows does not allow it for this output. You can change that in the sound settings, in the properties of the output."),
        Refusal::NoFormat => tr("This output takes none of the formats, so it stays shared."),
        Refusal::Failed => tr("This output did not open, so it stays shared."),
    }
}

impl Extras {
    /// Whether the output that is chosen is wanted for Rustify alone.
    pub fn is_exclusive(&self) -> bool {
        offered() && self.exclusive_outputs.contains(self.output.as_deref().unwrap_or_default())
    }
    /// The output as the player wants to hear of it.
    pub fn output_id(&self) -> Option<String> {
        match self.is_exclusive() {
            true => Some(rustify_player::exclusive_id(self.output.as_deref())),
            false => self.output.clone(),
        }
    }
}
impl Desk {
    pub fn set_exclusive(&mut self, on: bool) {
        let output = self.extra.output.clone().unwrap_or_default();
        if on {
            self.extra.exclusive_outputs.insert(output);
        } else {
            self.extra.exclusive_outputs.remove(&output);
        }
        self.v.refused = None;
        self.send_output();
        self.save()
    }
    /// What the output gets while it is ours alone.
    pub fn exclusive_format(&self) -> Option<signal::DeviceFormat> {
        match self.local.exclusive? {
            Exclusive::Held { rate, bits, .. } => Some(signal::DeviceFormat { rate, bits }),
            Exclusive::Refused(_) => None,
        }
    }
    /// Says it once when an output is shared that was wanted alone.
    pub fn tell_refusal(&mut self, ctx: &mut Context) {
        match self.local.exclusive {
            Some(Exclusive::Refused(no)) if self.v.refused != Some(no) => {
                self.v.refused = Some(no);
                self.because(reasons::What::Refused(no));
                // The card in the panel says it already, unless one has to scroll to its words.
                if self.v.pane != Pane::AudioOutput || self.v.exclusive_low {
                    ctx.toast(Some(Icon::Info), why(no))
                }
            }
            Some(Exclusive::Held { .. }) => self.v.refused = None,
            _ => {}
        }
    }
    /// The switch at the bottom of the panel, whatever is above it. Returns the height that is left for that, and whether
    /// the panel is too low for both: then the switch comes after the outputs, with [`Self::exclusive_card`].
    pub fn exclusive_switch(&mut self, ui: &mut Ui) -> (f32, bool) {
        let a = ui.available();
        self.v.exclusive_low = offered() && a.height() < PINNED;
        if !offered() || self.v.exclusive_low {
            return (a.height(), self.v.exclusive_low);
        }
        let top = self.exclusive_card(ui, Some(a));
        (top - a.top() - 10., false)
    }
    /// The card with the switch, at the bottom of `pinned` or below what is there already. Returns where it begins.
    pub fn exclusive_card(&mut self, ui: &mut Ui, pinned: Option<Rect>) -> f32 {
        let mut on = self.extra.is_exclusive();
        let says = match self.local.exclusive.filter(|_| on) {
            None if on => Says::Waits,
            None => Says::Off,
            Some(Exclusive::Held { .. }) => Says::Plays,
            Some(Exclusive::Refused(no)) => Says::No(no),
        };
        let inner = pinned.map_or(ui.available_width(), |a| a.width()) - 36.;
        let words = |ui: &mut Ui, says| {
            let text = match says {
                Says::Off => tr("Plays past the mixer of Windows, and other programs have no sound.").to_owned(),
                Says::Waits => tr("Rustify takes the output when the music starts.").to_owned(),
                Says::Plays => match self.exclusive_format() {
                    Some(f) => tf("Playing at {format}, past the mixer of Windows", &[("format", &f.words())]),
                    None => return None,
                },
                Says::No(no) => why(no).to_owned(),
            };
            Some(ui.layout_text(&text, &TextStyle::new(12.5).wrap(inner)))
        };
        let tuning = motion::tune(motion::Move::Panel, Tuning::new(0.4, 1.));
        let id = ui.make_id("exclusive");
        let tall = TOP + words(ui, says).map_or(19., |l| l.size.y) + 15.;
        let tall = if self.extra.reduce { tall } else { ui.ctx.animate(id.with("tall"), tall, tuning) };
        // The panel of the Spotify version ends without a margin.
        let end = if css::spotify() { 12. } else { 0. };
        let a = match pinned {
            Some(a) => sub(a, 0., a.height() - tall - end, a.width(), tall),
            None => row(ui, tall),
        };
        if css::apple() {
            apple_devices::plate(ui, a, 0.)
        } else {
            card(ui, "exclusive-card", a, 22., 0.)
        }
        let label = tr("Exclusive mode");
        text_snug(ui, sub(a, 18., 13., inner - 56., 32.), label, 15., Weight::Semibold, text_color());
        let opacity = ui.opacity;
        for one in ALL {
            // One goes before the other comes.
            let t = ui.ctx.animate_bool(id.with(one), one == says, tuning).clamp(0., 1.) * 2. - 1.;
            if t > 0.001 {
                if let Some(l) = words(ui, one) {
                    ui.opacity = opacity * t;
                    let color = if matches!(one, Says::Plays) { accent_color().lerp(muted_color(), 0.3) } else { muted_color() };
                    ui.painter().text(vec2(a.left() + 18., a.top() + TOP), &l, color)
                }
            }
        }
        ui.opacity = opacity;
        let (size, y) = if css::spotify() { (36., 16.5) } else { (52., 15.5) };
        let r = ui.in_rect("exclusive-switch", sub(a, a.width() - 16. - size, y, size, 32.), |ui| ui.add(Toggle::new(&mut on).scale(0.86).tint(accent_color())));
        ui.ctx.access_label(r.id, label);
        if r.changed() {
            self.set_exclusive(on)
        }
        a.top()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_output_has_its_own_switch() {
        let mut e = Extras::default();
        assert_eq!((e.is_exclusive(), e.output_id()), (false, None));
        e.exclusive_outputs.insert("dac".into());
        assert_eq!(e.output_id(), None, "that of the system is still shared");
        e.output = Some("dac".into());
        assert_eq!(e.is_exclusive(), offered());
        assert_eq!(e.output_id() != e.output, offered());
        let old: Extras = serde_json::from_str("{\"output\":\"dac\"}").unwrap();
        assert!(!old.is_exclusive());
        let again: Extras = serde_json::from_str(&serde_json::to_string(&e).unwrap()).unwrap();
        assert_eq!(again.is_exclusive(), offered())
    }
}
