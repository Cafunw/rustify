//! A taste of a song, heard while the pointer is on its row or drags the line of the time. What plays waits
//! meanwhile: its state, the queue and everything that shows them stay as they are.
use super::*;

pub(super) struct Bite {
    uri: String,
    /// The place that was asked for, from 0 to 1.
    at: f32,
    output: AudioOutput,
}
/// The end of a song is not worth hearing, and too short for it.
pub const TASTE_END: u64 = 4_000;
/// Nobody asked for so long, so the window may be gone, and nobody would ever let the song that plays go on.
const FORGOTTEN: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(super) struct Taste {
    /// Nothing while a song is only looked for. What plays waits all the same.
    bite: Option<Bite>,
    asked: Option<Instant>,
}

impl Engine {
    /// Goes to this place of a song. It comes from the disk if it is there, and otherwise from `data`, a sound
    /// file. Without either, everything stays as it is.
    pub(super) fn taste(&mut self, uri: String, data: Option<Arc<Vec<u8>>>, at: f32) {
        let at = at.clamp(0., 1.);
        if let Some(b) = self.taste.bite.as_mut().filter(|b| b.uri == uri) {
            self.taste.asked = Some(Instant::now());
            if b.at != at {
                b.at = at;
                go(&b.output, at)
            }
            return;
        }
        let Ok(output) = self.open_taste(&uri, data) else { return };
        go(&output, at);
        self.stop_clip();
        self.swallow();
        self.taste = Taste { bite: Some(Bite { uri, at, output }), asked: Some(Instant::now()) };
        self.taste_tick();
    }

    fn open_taste(&self, uri: &str, data: Option<Arc<Vec<u8>>>) -> Result<AudioOutput, String> {
        let local = rustify_core::local_files::is_local_uri(uri).then(|| rustify_core::local_files::path_for_uri(uri)).flatten();
        let kept = || self.cache.open(uri).or_else(|| self.cache.open(&known_relink(uri)?));
        let decoder = match (local, data) {
            (Some(path), _) => StreamDecoder::file(&path)?,
            (None, Some(data)) => StreamDecoder::bytes(data, "mp3")?,
            (None, None) => StreamDecoder::cached(kept().ok_or("not on the disk")?.1)?,
        };
        AudioOutput::cue_decoder(self.as_it_plays(uri, decoder), 0, self.own_output(), self.eq.clone(), self.own_volume())
    }
    /// The song sounds the way it does when it plays: in its key, with as much of its voice, and as loud.
    pub(super) fn as_it_plays(&self, uri: &str, decoder: StreamDecoder) -> StreamDecoder {
        let song = Track { uri: uri.to_owned(), ..Default::default() };
        decoder.transposed(self.transpose.shift(&song)).without_voice(transpose::voice_off(self.voice, &song)).leveled(self.level(&song).0)
    }
    /// Says whether what plays has to wait for something else.
    pub(super) fn note_held(&mut self) {
        let held = self.taste.asked.is_some() || self.preview_holds_main;
        if std::mem::replace(&mut self.state.held, held) != held {
            self.publish()
        }
    }

    /// The pointer has left the song. What plays goes on waiting, as another one may come.
    pub(super) fn swallow(&mut self) {
        if let Some(b) = self.taste.bite.take() {
            b.output.fade_out(Duration::from_millis(140))
        }
        if self.state.taste.take().is_some() {
            self.publish()
        }
    }

    pub(super) fn end_taste(&mut self) {
        self.swallow();
        if self.taste.asked.take().is_some() {
            if let Some(player) = self.player.as_ref().filter(|_| self.state.is_playing()) {
                player.resume()
            }
        }
        self.note_held()
    }

    /// Whether there is one, or one is about to come.
    pub(super) fn taste_tick(&mut self) -> bool {
        let Some(asked) = self.taste.asked else { return false };
        if asked.elapsed() > FORGOTTEN || self.taste.bite.as_ref().is_some_and(|b| b.output.is_lost()) {
            self.end_taste();
            return false;
        }
        self.note_held();
        // Again each time: a song that was still loading may have begun just now.
        if let Some(player) = self.player.as_ref().filter(|_| self.state.is_playing()) {
            player.pause()
        }
        let Some(b) = &self.taste.bite else { return true };
        if b.output.is_finished() {
            go(&b.output, b.at)
        }
        // In steps of a tenth of a second, which is enough for a line that fills up.
        let now = Some((b.output.position_ms() / 100 * 100, b.output.total_ms()));
        if self.state.taste != now {
            self.state.taste = now;
            self.publish()
        }
        true
    }

    pub(super) fn before_taste(&mut self, command: &PlayerCommand) {
        match command {
            PlayerCommand::SetVolume(v) if !self.is_away() => {
                if let Some(b) = &self.taste.bite {
                    b.output.set_volume(v.clamp(0., 1.5))
                }
            }
            // What the listener wants to hear now is something else.
            PlayerCommand::PlayContext { .. }
            | PlayerCommand::PlayTrack(_)
            | PlayerCommand::PlayOnce(_)
            | PlayerCommand::PlayUpcoming(_)
            | PlayerCommand::PlayClip { .. }
            | PlayerCommand::PreviewMix { .. }
            | PlayerCommand::TogglePause
            | PlayerCommand::SetPaused(_)
            | PlayerCommand::Next
            | PlayerCommand::Previous
            | PlayerCommand::Transfer { .. }
            | PlayerCommand::Stop => self.end_taste(),
            _ => (),
        }
    }
}

fn go(output: &AudioOutput, at: f32) {
    let last = output.total_ms().saturating_sub(TASTE_END);
    let _ = output.seek_ms((last as f64 * at as f64) as u64);
    output.resume()
}
