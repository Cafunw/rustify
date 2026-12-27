//! What stands above the songs that come, and what can be done with all of them.
use super::*;
use menus::Menu;
use std::{rc::Rc, sync::mpsc};

/// Spotify takes no more songs for one playlist.
const MOST: usize = 10_000;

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

impl Desk {
    /// How long the queue goes on, to the minute. Nothing where nobody can say.
    pub fn queue_time(&self) -> Option<String> {
        let a = &self.audio;
        let rest = a.duration_ms.saturating_sub(a.position_ms) as f64 / a.speed().max(0.1) as f64;
        let minutes = (a.upcoming_ms? + rest as u64).div_ceil(60_000);
        Some(tf("{time} left", &[("time", &format_duration_long(minutes * 60_000))]))
    }
    /// What belongs to the whole queue: how long it goes on, and a button that saves it. They have the line `a` to
    /// themselves, or its right end next to a title that is `beside` wide.
    pub fn queue_tools(&mut self, ui: &mut Ui, a: Rect, beside: Option<f32>) {
        if self.audio.upcoming.is_empty() || self.audio.now_playing.is_none() {
            return;
        }
        let time = self.queue_time().unwrap_or_default();
        let end = a.width() - BUTTON - 6.;
        let (size, weight) = if css::spotify() { (12.6, Weight::Regular) } else { (13., Weight::Medium) };
        let id = ui.make_id("queue-time");
        changing(ui, id, &time, size, weight, MUTED, |w| match beside {
            Some(title) => {
                let w = w.min(end - title - 14.).max(0.);
                sub(a, end - w, 0., w, a.height())
            }
            None => sub(a, 4., 0., w.min(end - 4.), a.height()),
        });
        let b = Rect::from_center_size(vec2(a.right() - BUTTON * 0.5, a.center().y), Vec2::splat(BUTTON));
        if icon(ui, "save-queue", b, Icon::PlusCircle, tr("Save queue as a playlist"), false) {
            self.save_queue(ui.ctx, b)
        }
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
        let Some(saving) = &self.v.queue_saving else { return };
        let songs = match saving.coming.try_recv() {
            Ok(songs) => songs,
            Err(mpsc::TryRecvError::Empty) => return ctx.request_repaint(),
            Err(_) => return self.v.queue_saving = None,
        };
        let from = saving.from;
        self.v.queue_saving = None;
        let all = songs.len();
        let mut songs: Vec<Track> = songs.into_iter().filter(|t| t.uri.starts_with("spotify:") && !local_files::is_local_uri(&t.uri)).collect();
        let local = all - songs.len();
        songs.truncate(MOST);
        if songs.is_empty() {
            return ctx.toast(Some(Icon::Info), tr("Local files can’t be added to a playlist."));
        }
        if local > 0 {
            ctx.toast(Some(Icon::Info), i18n::tn("{count} local file is left out.", "{count} local files are left out.", local as u64))
        }
        let name = tf("Queue from {date}", &[("date", &pages::day(&stats::today(), false))]);
        self.v.create_add_track = Some(songs.into());
        ctx.set_focus(None);
        self.popup_from(ctx, Menu::Edit { uri: String::new(), name, desc: String::new(), folder: false }, Some(from))
    }
}
