//! What happens to the sound on its way from the file to the speaker.
use super::*;
use ui_kit::*;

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
}
