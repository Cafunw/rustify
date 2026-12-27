//! Notes on single songs of the listener's playlists: why it is there, who showed it to them. They are private, and
//! Spotify never gets them: its own notes are only in its app for phones, and nothing that is loaded here has them.
use super::*;
use library::Rows;
use menus::Menu;
use rust_glass::geometry::{lerp, smoothstep};
use serde::{Deserialize, Serialize};

/// More than that is no note.
const MOST: usize = 600;
/// How wide the text of one is next to its mark.
const WRAP: f32 = 290.;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    /// The id of the row, and the song in it. A song that is taken back into its playlist has another id there.
    row: String,
    song: String,
    text: String,
}
/// One that is being written.
#[derive(Clone)]
pub struct Draft {
    list: String,
    row: String,
    song: Track,
    text: String,
    before: String,
}
impl Draft {
    pub fn key(&self) -> String {
        format!("note:{}:{}", self.list, self.row)
    }
    /// Whether it replaces one.
    pub fn there(&self) -> bool {
        !self.before.is_empty()
    }
}
/// One that was changed or deleted, for whoever wants it back.
pub struct Gone {
    number: u64,
    list: String,
    row: String,
    song: String,
    text: String,
}
/// Which note belongs to row `at`. One whose row is gone goes to the first other row with its song that has none.
fn find(notes: &[Note], uids: &[String], songs: &[Track], at: usize) -> Option<usize> {
    let (row, song) = (uids.get(at)?, &songs.get(at)?.uri);
    let of = |row: &String| notes.iter().position(|n| n.row == *row && !row.is_empty());
    of(row).or_else(|| {
        let i = notes.iter().position(|n| n.song == *song && !uids.contains(&n.row))?;
        let earlier = (0..at).any(|k| songs[k].uri == *song && uids.get(k).is_some_and(|u| of(u).is_none()));
        (!earlier).then_some(i)
    })
}
/// The card with the text of a note above `anchor`, after the pointer rests there for a moment.
fn bubble(ctx: &mut Context, id: Id, anchor: Rect, text: &str) {
    let key = id.with("note-card");
    let (since, frame): (f64, u64) = ctx.get(key);
    let since = if frame + 1 < ctx.frame || ctx.input.down { ctx.time } else { since };
    ctx.set(key, (since, ctx.frame));
    let waited = ctx.time - since - 0.25;
    if waited <= 0. {
        return ctx.request_repaint_after(Duration::from_secs_f64(0.001 - waited));
    }
    let t = if ctx.theme.reduce_motion { 1. } else { (waited / 0.18).min(1.) as f32 };
    if t < 1. {
        ctx.request_repaint()
    }
    let l = ctx.layout_text(text, &TextStyle::new(13.).weight(Weight::Medium).wrap(WRAP));
    let size = l.size + vec2(28., 22.);
    let up = anchor.top() - 8. - size.y > 6.;
    let y = if up { anchor.top() - 8. - size.y * 0.5 } else { anchor.bottom() + 8. + size.y * 0.5 };
    let r = Rect::from_center_size(vec2(anchor.center().x, y), size).clamp_inside(ctx.screen.shrink(6.));
    let e = smoothstep(0., 1., t);
    // In the look of Spotify things appear, they do not grow.
    let from = if css::spotify() { 1. } else { 0.92 };
    let r = r.scale_from_center(lerp(from, 1., e), lerp(from, 1., e));
    let layer = ctx.layer(Id::new("tooltip"), Order::Tooltip);
    if css::spotify() {
        let mut p = ctx.painter(layer, Rect::EVERYTHING);
        p.shadow(r, 6., 12., Color::black(0.4 * e));
        p.fill(r, 6., spotify::card_color().lerp(WHITE, 0.1).fade(e));
        return p.text_centered(r, &l, text_color().fade(e), 1.);
    }
    let mut g = Glass::new(r, Corner::Radius(15.), ctx.theme.thick).presence(e);
    g.material.shadow_radius = 16.;
    g.material.shadow_y = 5.;
    let back = ctx.prepare_glass(key, &mut g, false);
    let mut p = ctx.painter(layer, Rect::EVERYTHING);
    p.glass(&g);
    p.text_centered(r, &l, back.surface().text_color().fade(e), 1.)
}
/// Draws the window in which one is written. Returns whether it shall be kept as it is now; an empty one goes.
pub fn dialog(ui: &mut Ui, a: Rect, d: &mut Draft, focus: &mut bool, close: &mut bool) -> bool {
    heading(ui, if d.there() { tr("Edit note") } else { tr("Add note") });
    let line = row(ui, 20.);
    let song = if d.song.artist_names.is_empty() { d.song.title.clone() } else { format!("{} · {}", d.song.title, d.song.artist_names) };
    text(ui, line, &song, 13.5, Weight::Medium, MUTED);
    ui.space(4.);
    let enter = ui.enabled && (ui.ctx.input.modifiers.command || ui.ctx.input.modifiers.ctrl) && ui.ctx.input.take_key(Key::Enter);
    let r = ui.add(TextEdit::new(&mut d.text).width(a.width()).rows(4).hint(tr("Why is this song here?")));
    if std::mem::take(focus) {
        ui.ctx.set_focus(Some(r.id))
    }
    if d.text.chars().count() > MOST {
        d.text = d.text.chars().take(MOST).collect()
    }
    let line = row(ui, 20.);
    text(ui, line, tr("Only you can see it. It stays on this computer."), 12.5, Weight::Regular, MUTED);
    let ready = d.text.trim() != d.before && (d.there() || !d.text.trim().is_empty());
    if d.there() {
        let w = button_width(ui, tr("Delete"), 14., 32., 90.);
        if pill(ui, "note-delete", rect(a.left(), a.bottom() - 39., w, 39.), tr("Delete"), None, false) {
            d.text.clear();
            return true;
        }
    }
    menus::buttons_if(ui, a, tr("Save"), Tone::Main, ready, close) || enter && ready
}
impl Desk {
    /// The note on row `at` of `list`, if it is one of the listener's own.
    pub fn note_on(&self, list: &Rows, at: usize) -> Option<&str> {
        let own = list.own?;
        let notes = self.extra.row_notes.get(list.uri).filter(|n| !n.is_empty())?;
        find(notes, &own.uids, &own.tracks, at).map(|i| notes[i].text.as_str())
    }
    /// The window to write one on the row `row` of `list`.
    pub fn note_draft(&self, list: &str, row: &str) -> Option<Draft> {
        let Page::List(l) = &**self.pages.get(&Route::item(list))? else { return None };
        let at = l.uids.iter().position(|u| u == row)?;
        let notes = self.extra.row_notes.get(list).map_or(&[][..], Vec::as_slice);
        let text = find(notes, &l.uids, &l.tracks, at).map(|i| notes[i].text.clone()).unwrap_or_default();
        Some(Draft { list: list.to_owned(), row: row.to_owned(), song: l.tracks.get(at)?.clone(), before: text.clone(), text })
    }
    pub fn write_note(&mut self, ctx: &mut Context, list: &str, row: &str) {
        if let Some(d) = self.note_draft(list, row) {
            self.popup(ctx, Menu::Note(Box::new(d)));
            // The letters go there at once.
            self.v.menu_focus = true
        }
    }
    /// Puts `text` on a row, and nothing if it is empty. Returns what was there.
    fn put_note(&mut self, list: &str, row: &str, song: &str, text: &str) -> String {
        let found = match self.pages.get(&Route::item(list)).map(AsRef::as_ref) {
            Some(Page::List(l)) => l.uids.iter().position(|u| u == row).map(|at| (l, at)),
            _ => None,
        };
        let notes = self.extra.row_notes.entry(list.to_owned()).or_default();
        let old = match found {
            Some((l, at)) => find(notes, &l.uids, &l.tracks, at),
            None => notes.iter().position(|n| n.row == row),
        };
        let before = old.map(|i| notes.remove(i).text).unwrap_or_default();
        if !text.is_empty() {
            notes.push(Note { row: row.to_owned(), song: song.to_owned(), text: text.to_owned() })
        }
        if notes.is_empty() {
            self.extra.row_notes.remove(list);
        }
        self.save();
        before
    }
    pub fn keep_note(&mut self, ctx: &mut Context, d: &Draft) {
        let text = d.text.trim();
        let before = self.put_note(&d.list, &d.row, &d.song.uri, text);
        if let Some(old) = self.v.note_gone.take() {
            ctx.close_toast(old.number)
        }
        if before.is_empty() || before == text {
            return;
        }
        let number = self.v.undo_number;
        self.v.undo_number += 1;
        self.v.note_gone = Some(Gone { number, list: d.list.clone(), row: d.row.clone(), song: d.song.uri.clone(), text: before });
        ctx.toast_action(Some(Icon::Memo), if text.is_empty() { tr("Note deleted") } else { tr("Note changed") }, tr("Undo"), number)
    }
    /// Brings the last one back if that is what `number` stands for, or, without one, if it was the last thing done.
    pub fn undo_note(&mut self, ctx: &mut Context, number: Option<u64>) -> bool {
        let Some(n) = self.v.note_gone.as_ref().map(|g| g.number) else { return false };
        let last = self.pending.is_none() && self.v.undos.last().is_none_or(|u| u.0 < n) && self.v.queue_cleared.is_none_or(|c| c.0 < n);
        if !number.map_or(last, |x| x == n) {
            return false;
        }
        if let Some(g) = self.v.note_gone.take() {
            self.put_note(&g.list, &g.row, &g.song, &g.text);
        }
        ctx.close_toast(n);
        true
    }
    /// How much of the mark on a row is there, from 0 to 1.
    pub fn note_comes(&self, ui: &mut Ui, id: Id, noted: bool) -> f32 {
        let tuning = match css::skin() {
            Skin::Glass => Tuning::new(0.36, 0.62),
            Skin::Spotify => Tuning::new(0.16, 1.),
            Skin::Apple => Tuning::new(0.32, 1.),
        };
        ui.ctx.animate_bool(id.with("note"), noted, tuning).max(0.)
    }
    /// The mark behind the title of a song, from `at` on to the right. It shows its text to a pointer that rests there,
    /// and a click opens it. Returns whether the pointer is on it.
    pub fn note_mark(&mut self, ui: &mut Ui, id: Id, at: Vec2, comes: f32, list: &Rows, src: usize, color: Color) -> bool {
        let spot = Rect::from_center_size(at + vec2(9., 0.), vec2(20., 22.));
        let glyph = |ui: &mut Ui, h: f32| {
            let old = ui.opacity;
            ui.opacity *= comes.min(1.);
            let z = 14.5 * if css::spotify() { 1. } else { comes };
            ui.painter().icon(spot.center(), z, Icon::Memo, color.lerp(WHITE, h));
            ui.opacity = old
        };
        let Some(note) = self.note_on(list, src).map(str::to_owned) else {
            glyph(ui, 0.);
            return false;
        };
        let label = tf("Note: {text}", &[("text", &note)]);
        let (r, h) = hit(ui, id.with("note-mark"), spot, &label);
        glyph(ui, h);
        if r.hovered || ui.ctx.shows_focus(r.id) {
            bubble(ui.ctx, r.id, spot, &note)
        }
        if r.clicked() {
            if let Some(row) = list.own.and_then(|l| l.uids.get(src)) {
                self.write_note(ui.ctx, list.uri, row)
            }
        }
        r.hovered
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_stays_with_its_song() {
        let song = |u: &str| Track { uri: u.into(), ..Default::default() };
        let ids = |all: &[&str]| all.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let note = |row: &str, song: &str| Note { row: row.into(), song: song.into(), text: format!("on {row}") };
        let songs = [song("a"), song("b"), song("a"), song("c")];
        let notes = [note("3", "a"), note("4", "c")];
        let found = |notes: &[Note], uids: &[&str]| (0..4).map(|i| find(notes, &ids(uids), &songs, i)).collect::<Vec<_>>();
        // The same song twice: it is on the row it was written on.
        assert_eq!(found(&notes, &["1", "2", "3", "4"]), [None, None, Some(0), Some(1)]);
        // The rows were loaded with other ids: it goes to one of the two, not to both.
        assert_eq!(found(&notes, &["5", "6", "7", "4"]), [Some(0), None, None, Some(1)]);
        // Rows without an id have none, and neither do those that are not there.
        assert_eq!(found(&[note("", "x")], &["", "", "", ""]), [None; 4]);
        assert_eq!(find(&notes, &ids(&["1"]), &songs, 3), None);
        // What another version of the program wrote is no obstacle.
        let read: Note = serde_json::from_str(r#"{"text":"hi","later":1}"#).unwrap();
        assert_eq!(read.text, "hi")
    }
}
