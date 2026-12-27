//! What stands above the songs that come, and what can be done with all of them.
use super::*;
use menus::Menu;
use std::sync::mpsc;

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

impl Desk {
    /// What belongs to the whole queue, at the right end of the line `a`.
    pub fn queue_tools(&mut self, ui: &mut Ui, a: Rect) {
        if self.audio.upcoming.is_empty() || self.audio.now_playing.is_none() {
            return;
        }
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
