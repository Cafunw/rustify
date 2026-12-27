//! What stands above the songs that come, and what can be done with all of them.
use super::*;
use menus::Menu;
use std::{rc::Rc, sync::mpsc};

/// Spotify takes no more songs for one playlist.
pub const MOST: usize = 10_000;

/// The parts of the queue that belong to the listener.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// What was added to play next.
    Own,
    /// What waits for the end of the album or playlist.
    After,
}
/// Songs that were cleared, for the moment in which they go out of sight.
pub struct Gone {
    part: Part,
    label: String,
    /// How far below the beginning of the list each of them was.
    songs: Vec<(f32, Track)>,
    asked: f64,
    /// Since when they are not in the queue any more.
    since: Option<f64>,
}
impl Gone {
    pub fn new(part: Part, label: &str, songs: Vec<(f32, Track)>, asked: f64) -> Self {
        Self { part, label: label.into(), songs, asked, since: None }
    }
}
/// A queue that is to become a playlist. The player is asked for all of it, as the panel only knows its beginning.
pub struct Saving {
    coming: mpsc::Receiver<Vec<Track>>,
    /// The button that was pressed.
    from: Rect,
}
/// The button that makes a playlist of the queue.
const BUTTON: f32 = 30.;

/// Words that go over into others when they change.
#[derive(Clone, Default)]
struct Words {
    old: Rc<str>,
    new: Rc<str>,
    at: f64,
    frame: u64,
}
/// Draws `s` where `place` says for its width, and moves to it from what stood there before.
fn changing(ui: &mut Ui, id: Id, s: &str, size: f32, weight: Weight, c: Color, place: impl Fn(f32) -> Rect) {
    // How long it takes, and how far the words travel.
    let (secs, way) = match css::skin() {
        Skin::Glass => (0.38, 9.),
        Skin::Spotify => (0.14, 0.),
        Skin::Apple => (0.32, 4.),
    };
    let mut w: Words = ui.ctx.get(id);
    if *w.new != *s {
        // One that was not seen a moment ago is there at once.
        let seen = w.frame + 2 >= ui.ctx.frame;
        w.old = if seen { w.new } else { s.into() };
        w.new = s.into();
        w.at = if seen { ui.ctx.time } else { f64::MIN }
    }
    w.frame = ui.ctx.frame;
    let t = if ui.ctx.theme.reduce_motion { 1. } else { ((ui.ctx.time - w.at) / secs).clamp(0., 1.) as f32 };
    if t < 1. {
        ui.ctx.request_repaint()
    }
    let e = 1. - (1. - t).powi(3);
    for (s, shown, y) in [(&w.old, 1. - e, -way * e), (&w.new, e, way * (1. - e))] {
        if shown > 0.01 && !s.is_empty() {
            let a = place(ui.ctx.measure(s, size, weight).x.ceil() + 1.);
            text(ui, a.translate(vec2(0., y)), s, size, weight, c.fade(shown))
        }
    }
    ui.ctx.set(id, w)
}

/// How wide the button is that clears a part of the queue.
fn clear_width(ui: &mut Ui) -> f32 {
    match css::skin() {
        Skin::Glass => 64.,
        Skin::Spotify => ui.ctx.measure(tr("Clear"), 12.6, Weight::Bold).x + 1.,
        Skin::Apple => ui.ctx.measure(tr("Clear"), 13., Weight::Semibold).x + 1.,
    }
}

/// Those of the songs that a new playlist can have, which are not the files of this computer. Says so if some are left out.
pub fn savable(ctx: &mut Context, songs: Vec<Track>) -> Option<Vec<Track>> {
    let all = songs.len();
    let songs: Vec<Track> = songs.into_iter().filter(|t| t.uri.starts_with("spotify:") && !local_files::is_local_uri(&t.uri)).collect();
    let local = all - songs.len();
    if songs.is_empty() {
        ctx.toast(Some(Icon::Info), tr("Local files can’t be added to a playlist."));
        return None;
    }
    if local > 0 {
        ctx.toast(Some(Icon::Info), i18n::tn("{count} local file is left out.", "{count} local files are left out.", local as u64))
    }
    Some(songs)
}

impl Desk {
    /// How long the queue goes on, to the minute. Nothing where nobody can say.
    #[cfg(feature = "lab")]
    pub fn queue_time(&self) -> Option<String> {
        self.queue_times().map(|[long, _]| long)
    }
    /// The same in some words and in fewer.
    fn queue_times(&self) -> Option<[String; 2]> {
        let a = &self.audio;
        let rest = upnext::still_plays(a, self.longer())?;
        let minutes = (a.upcoming_ms? + rest as u64).div_ceil(60_000);
        let time = format_duration_long(minutes * 60_000);
        Some([tf("{time} left", &[("time", &time)]), time])
    }
    /// What belongs to the whole queue: how long it goes on, a button that saves it and one for those before it. They have the line `a` to
    /// themselves, or its right end next to a title that is `beside` wide.
    pub fn queue_tools(&mut self, ui: &mut Ui, a: Rect, beside: Option<f32>) {
        let all = !self.audio.upcoming.is_empty() && self.audio.now_playing.is_some();
        let mut there = |key: &str, on: bool| ui.ctx.animate_bool(Id::new(key), on, Tuning::SMOOTH).clamp(0., 1.);
        let earlier = there("earlier-there", self.has_earlier());
        let guests = there("guests-there", all && self.has_guest_button());
        // The other version has it next to AutoPlay.
        let tunes = all && self.has_tune_button() && !css::apple();
        let tune = there("tune-there", tunes);
        if !all && earlier < 0.01 {
            return;
        }
        let end = a.width() - BUTTON * (all as u8 as f32 + earlier + guests + tune) - 6.;
        let (size, weight) = if css::spotify() { (12.6, Weight::Regular) } else { (13., Weight::Medium) };
        // In a narrow panel there may only be room for the time itself, or for none.
        let room = end - beside.map_or(4., |title| title + 14.);
        let time = self.queue_times().filter(|_| all).into_iter().flatten().find(|s| ui.ctx.measure(s, size, weight).x + 1. <= room).unwrap_or_default();
        let id = ui.make_id("queue-time");
        changing(ui, id, &time, size, weight, MUTED, |w| match beside {
            Some(title) => {
                let w = w.min(end - title - 14.).max(0.);
                sub(a, end - w, 0., w, a.height())
            }
            None => sub(a, 4., 0., w.min(end - 4.), a.height()),
        });
        let b = Rect::from_center_size(vec2(a.right() - BUTTON * 0.5, a.center().y), Vec2::splat(BUTTON));
        if self.has_earlier() {
            let before = ui.opacity;
            ui.opacity *= earlier;
            let z = 0.6 + 0.4 * earlier;
            self.earlier_button(ui, Rect::from_center_size(b.center() - vec2(if all { BUTTON * earlier } else { 0. }, 0.), Vec2::splat(BUTTON * z)));
            ui.opacity = before
        }
        if tunes {
            let before = ui.opacity;
            ui.opacity *= tune;
            let at = b.center() - vec2(BUTTON * (1. + earlier), 0.);
            self.tune_button(ui, Rect::from_center_size(at, Vec2::splat(BUTTON * (0.6 + 0.4 * tune))));
            ui.opacity = before
        }
        if all && self.has_guest_button() {
            let before = ui.opacity;
            ui.opacity *= guests;
            let at = b.center() - vec2(BUTTON * (1. + earlier + tune), 0.);
            self.guest_button(ui, Rect::from_center_size(at, Vec2::splat(BUTTON * (0.6 + 0.4 * guests))));
            ui.opacity = before
        }
        if all && icon(ui, "save-queue", b, Icon::PlusCircle, tr("Save queue as a playlist"), false) {
            self.save_queue(ui.ctx, b)
        }
    }
    /// The name above the songs of one part, which goes along with them. Returns whether it was asked to clear them.
    pub fn queue_head(&mut self, ui: &mut Ui, id: &'static str, label: &str, clear: Option<Part>) -> bool {
        let (flat, apple) = (css::spotify(), css::apple());
        let b = row(ui, if flat { 52. } else { 32. });
        let at = vec2(0., b.top() - self.v.queue_top);
        let (off, shown) = self.v.queue_seats.seat(ui.ctx, Id::new(("queue-head", id)), at, b.height(), |_| at);
        let b = b.translate(off);
        // Music has none next to what comes, and no songs that wait for the end either.
        let clear = clear.is_some_and(|part| !apple || part == Part::After);
        if !b.intersects(&ui.clip) {
            return false;
        }
        let before = ui.opacity;
        ui.opacity *= shown;
        let (more, w) = (tr("Clear"), clear_width(ui));
        let pressed = if flat {
            let line = sidebar::side_title_in(ui, b, label);
            clear && link_text_ex(ui, (id, "clear"), sub(line, line.width() - w, 0., w, line.height()), more, 12.6, Weight::Bold, MUTED).0
        } else {
            text(ui, sub(b, 4., 2., b.width() - 18. - w, 26.), label, 13., Weight::Semibold, MUTED);
            if apple {
                clear && link_text_ex(ui, (id, "clear"), sub(b, b.width() - w - 6., 2., w, 26.), more, 13., Weight::Semibold, accent_color()).0
            } else {
                clear && pill(ui, (id, "clear"), sub(b, b.width() - w, 0., w, 28.), more, None, false)
            }
        };
        ui.opacity = before;
        pressed
    }
    /// Draws what was cleared a moment ago where it was. `empty` says for the own songs, and for those that waited,
    /// whether there are none.
    pub fn queue_leaves(&mut self, ui: &mut Ui, empty: [bool; 2]) {
        let Some(mut gone) = self.v.queue_gone.take() else { return };
        let now = ui.ctx.time;
        if !empty[gone.part as usize] {
            // The player takes a moment. Songs that came back are not going any more.
            if gone.since.is_none() && now - gone.asked < 1. {
                self.v.queue_gone = Some(gone)
            }
            return;
        }
        let (secs, way) = match css::skin() {
            Skin::Glass => (0.26, 10.),
            Skin::Spotify => (0.14, 0.),
            Skin::Apple => (0.24, 5.),
        };
        let t = ((now - *gone.since.get_or_insert(now)) / secs) as f32;
        let Some(first) = gone.songs.first().map(|s| s.0).filter(|_| t < 1. && !ui.ctx.theme.reduce_motion) else { return };
        ui.ctx.request_repaint();
        let flat = css::spotify();
        let (a, spacing, before) = (ui.available(), ui.spacing, ui.opacity);
        let y = self.v.queue_top - way * t * t;
        ui.opacity *= 1. - t * t * (3. - 2. * t);
        let head = if flat { 52. } else { 32. };
        let head = rect(a.left(), y + first - spacing - head, a.width(), head);
        if flat {
            sidebar::side_title_in(ui, head, &gone.label);
        } else {
            let w = head.width() - 18. - clear_width(ui);
            text(ui, sub(head, 4., 2., w, 26.), &gone.label, 13., Weight::Semibold, MUTED)
        }
        // Nothing of them can be pressed.
        let targets = self.v.right_targets.len();
        for (n, (top, t)) in gone.songs.iter().enumerate() {
            let b = rect(a.left(), y + top, a.width(), if flat { sidebar::ROW_HEIGHT } else { 48. });
            if !b.intersects(&ui.clip) {
                continue;
            }
            let item = recent_item_from_track(t);
            if flat {
                self.side_row(ui, b, &item, t.explicit, 0., false)
            } else {
                let by = ui.make_id(("queue-gone", n));
                self.queue_row(ui, by, b, &item, t.explicit, &format_ms(t.duration_ms), 0., (false, false))
            }
        }
        self.v.right_targets.truncate(targets);
        ui.opacity = before;
        self.v.queue_gone = Some(gone)
    }
    /// Says that there is more before the songs below than the list has room for.
    pub fn queue_more(&mut self, ui: &mut Ui) {
        let more = self.audio.upcoming_more;
        if more > 0 {
            let b = row(ui, 30.);
            let s = i18n::tn("{count} more song", "{count} more songs", more as u64);
            text(ui, sub(b, if css::spotify() { 8. } else { 4. }, 0., b.width() - 12., 26.), &s, 13., Weight::Medium, MUTED)
        }
    }
    /// Takes the songs of one part away, until the listener wants them back.
    pub fn clear_queue(&mut self, ctx: &mut Context, part: Part) {
        self.player.send(PlayerCommand::ClearQueue { after: part == Part::After });
        let n = self.v.undo_number;
        self.v.undo_number += 1;
        if let Some((old, _)) = self.v.queue_cleared.replace((n, self.local.context_revision)) {
            ctx.close_toast(old)
        }
        ctx.toast_action(Some(Icon::Queue), tr("Removed from the queue"), tr("Undo"), n)
    }
    /// Brings them back if that is what `number` stands for, or, without one, if it was the last thing done.
    pub fn undo_clear(&mut self, ctx: &mut Context, number: Option<u64>) -> bool {
        let Some((n, _)) = self.v.queue_cleared else { return false };
        let last = self.pending.is_none() && self.last_deed() == Some(n);
        if number.map_or(last, |x| x == n) {
            self.v.queue_cleared = None;
            self.player.send(PlayerCommand::UndoClear);
            ctx.close_toast(n);
            return true;
        }
        false
    }
    /// What the entry of a menu is called that puts songs behind all that plays now. There is none where nothing has
    /// an end to wait for, and other devices know no such songs.
    pub fn after_entry(&self) -> Option<&'static str> {
        let a = &self.audio;
        if self.remote_target().is_some() || a.now_playing.is_none() || a.context_len < 2 || a.context_uri == rustify_core::dj::URI {
            return None;
        }
        Some(if a.context_uri.starts_with("spotify:album:") {
            tr("Play after the current album")
        } else if a.context_uri.starts_with("spotify:playlist:") || a.context_uri == LIKED {
            tr("Play after the current playlist")
        } else {
            tr("Play after the current list")
        })
    }
    pub fn play_after(&mut self, ctx: &mut Context, tracks: &[Track]) {
        let tracks: Vec<Track> = tracks.iter().filter(|t| !self.track_blocked(t)).cloned().collect();
        if tracks.is_empty() {
            return ctx.toast(Some(Icon::Warning), tr("This artist is blocked."));
        }
        self.player.send(PlayerCommand::PlayAfter(tracks));
        ctx.toast(Some(Icon::Queue), tr("Added to queue"))
    }
    fn save_queue(&mut self, ctx: &mut Context, from: Rect) {
        let (tx, coming) = mpsc::channel();
        if self.remote_target().is_some() {
            // The other device only tells what is shown.
            let all = self.audio.now_playing.iter().chain(self.audio.upcoming.iter().map(|u| &u.track));
            _ = tx.send(all.filter(|t| t.narration.is_none()).cloned().collect())
        } else {
            self.player.send(PlayerCommand::WholeQueue(tx))
        }
        self.v.queue_saving = Some(Saving { coming, from });
        self.follow_queue(ctx)
    }
    /// Asks for the name of the playlist once the player has said what is in the queue.
    pub fn follow_queue(&mut self, ctx: &mut Context) {
        // What was cleared belongs to the album or playlist that played.
        if let Some((n, _)) = self.v.queue_cleared.filter(|c| c.1 != self.local.context_revision) {
            self.v.queue_cleared = None;
            ctx.close_toast(n)
        }
        let Some(saving) = &self.v.queue_saving else { return };
        let songs = match saving.coming.try_recv() {
            Ok(songs) => songs,
            Err(mpsc::TryRecvError::Empty) => return ctx.request_repaint(),
            Err(_) => return self.v.queue_saving = None,
        };
        let from = saving.from;
        self.v.queue_saving = None;
        let Some(songs) = savable(ctx, songs) else { return };
        let name = tf("Queue from {date}", &[("date", &pages::day(&stats::today(), false))]);
        self.new_playlist(ctx, songs, name, from)
    }
    /// Asks what a playlist with these songs is to be called, next to the button that is there for it.
    pub fn new_playlist(&mut self, ctx: &mut Context, mut songs: Vec<Track>, name: String, from: Rect) {
        songs.truncate(MOST);
        self.v.create_add_track = Some(songs.into());
        ctx.set_focus(None);
        self.popup_from(ctx, Menu::Edit { uri: String::new(), name, desc: String::new(), folder: false }, Some(from))
    }
}
