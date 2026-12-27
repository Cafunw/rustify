//! After a long pause a song goes on from the start of the line that was being sung, or of the bar where nobody
//! sings. A key that is held to go back or ahead goes from line to line.
use super::*;
use rust_glass::geometry::smoothstep;
use rustify_core::mix::Grid;
use rustify_player::{Again, GoOn, MOST_BACK};
use std::time::Instant;

/// Most pauses are over before that, and need nothing from anybody.
const SOON: Duration = Duration::from_millis(if cfg!(test) { 250 } else { 5000 });
/// After its last line a song rests for longer than this before nobody sings any more.
const BREATH: u64 = 1200;
/// Going back shortly after the start of a line means the one before it.
const BEFORE: u64 = 700;
/// A held key repeats faster than anybody could follow.
const STEP: f64 = 0.26;

/// The pause that is on, and the last time that a song went back to its line.
#[derive(Default)]
pub struct LineStart {
    /// The song, where it stands and since when.
    paused: Option<(u64, u64, Instant)>,
    told: bool,
    again: Option<Again>,
    back: Option<f64>,
    stepped: f64,
}

/// Where the line began that is sung at `at`, if somebody sings.
fn line_start(l: &lyrics::Lyrics, at: u64) -> Option<u64> {
    let n = playback::active_line(l, at)?;
    let line = &l.lines[n];
    let next = l.lines.get(n + 1).map_or(u64::MAX, |x| x.start_ms);
    let end = line.end_ms.filter(|ms| *ms > line.start_ms).unwrap_or(next);
    (!line.words.trim().is_empty() && line.words.trim() != "♪" && at <= end.saturating_add(BREATH)).then_some(line.start_ms)
}
fn bar_start(g: &Grid, at: u64) -> Option<u64> {
    let until = g.beats.partition_point(|b| u64::from(b.0) <= at);
    g.beats[..until].iter().rev().find(|b| b.1).map(|b| b.0.into())
}
/// The start of the line that comes `step` lines after the one at `at`.
fn next_line(l: &lyrics::Lyrics, at: u64, step: i64) -> Option<u64> {
    let mut starts = l.lines.iter().filter(|x| !x.words.trim().is_empty()).map(|x| x.start_ms);
    if step > 0 { starts.find(|ms| *ms > at) } else { Some(starts.take_while(|ms| ms + BEFORE < at).last().unwrap_or(0)) }
}

impl Desk {
    /// The lyrics of a song, also when nobody has looked at the page yet that came. `Some(None)` when it has none.
    fn words_of(&self, uri: &str) -> Option<Option<Arc<Page>>> {
        let key = Route::Lyrics(uri.into());
        let page = self.pages.get(&key).map(|p| Some(p.clone())).or_else(|| {
            self.waiting.iter().find_map(|e| match e {
                Event::Page(r, _, found) if *r == key => Some(found.as_ref().ok().cloned()),
                _ => None,
            })
        });
        page.or_else(|| self.errors.contains_key(&key).then_some(None))
    }
    /// Looks for the place where a paused song is to go on, and tells the player. That has it when it needs it,
    /// whoever starts the music again.
    pub fn follow_rest(&mut self) {
        let a = self.local.clone();
        let paused = a.now_playing.as_ref().filter(|t| !self.extra.goes_on_exactly && !a.is_on() && a.position_ms > 0 && t.uri.starts_with("spotify:track:"));
        let Some(song) = paused else {
            self.v.line_start.paused = None;
            return;
        };
        let now = (a.playback_generation, a.position_ms);
        if self.v.line_start.paused.is_none_or(|p| (p.0, p.1) != now) {
            self.v.line_start.paused = Some((now.0, now.1, Instant::now()));
            self.v.line_start.told = false;
            // Without frames nobody would look again, neither for the time nor for what comes then.
            tokio::spawn(async {
                for wait in [SOON, SOON, 2 * SOON] {
                    tokio::time::sleep(wait + Duration::from_millis(50)).await;
                    crate::tray::wake()
                }
            });
        }
        if self.v.line_start.told || self.v.line_start.paused.is_none_or(|p| p.2.elapsed() < SOON) {
            return;
        }
        self.ensure(&Route::Lyrics(song.uri.clone()));
        let (words, grid) = (self.words_of(&song.uri), self.grid(&song.uri));
        let Some(words) = words else { return };
        let (at, offset) = (a.position_ms, self.extra.offset as i64);
        let near = |ms: &u64| *ms < at && at - ms <= MOST_BACK;
        let line = match words.as_deref() {
            Some(Page::Lyrics(l)) => line_start(l, at.saturating_add_signed(offset)).map(|ms| ms.saturating_add_signed(-offset)).filter(near),
            _ => None,
        };
        let from = match (line, grid) {
            (Some(ms), _) => Some(ms),
            (None, Some(g)) => bar_start(&g, at).filter(near),
            // It may still be on its way.
            (None, None) => return,
        };
        self.v.line_start.told = true;
        if let Some(from_ms) = from {
            self.player.send(PlayerCommand::GoOnFrom(GoOn { generation: now.0, at_ms: at, from_ms }))
        }
    }
    /// Sees that a song has gone back to its line.
    pub fn follow_again(&mut self, ctx: &mut Context) {
        let (again, here) = (self.local.again, self.remote_target().is_none());
        let s = &mut self.v.line_start;
        if s.again != again {
            s.back = again.filter(|_| here && !ctx.theme.reduce_motion).map(|_| ctx.time);
            s.again = again
        }
        if s.back.is_some_and(|at| ctx.time - at > 0.8) {
            s.back = None
        }
        if s.back.is_some() {
            ctx.request_repaint()
        }
    }
    /// How much of the way back to the start of the line is over, for the lyrics and the line of the player.
    pub fn stepped_back(&self, ctx: &Context) -> f32 {
        let Some(at) = self.v.line_start.back else { return 1. };
        let t = |time: f64| ((ctx.time - at) / time).clamp(0., 1.) as f32;
        match css::skin() {
            Skin::Glass => past::swing(t(0.6)),
            Skin::Spotify => 1. - (1. - t(0.2)).powi(2),
            Skin::Apple => smoothstep(0., 1., t(0.75)),
        }
    }
    /// The position as the line of the player shows it: it slides back, too.
    pub fn shown_position(&self, ctx: &Context) -> u64 {
        let ms = self.audio.position_ms;
        let left = 1. - self.stepped_back(ctx);
        match self.v.line_start.again.filter(|_| left != 0.) {
            Some(a) => ms.saturating_add_signed((a.until_ms.saturating_sub(a.from_ms) as f32 * left) as i64),
            None => ms,
        }
    }
    /// Goes `step` lines ahead or back while a key is held. `false` where there are no lines to go by.
    pub fn seek_line(&mut self, ctx: &mut Context, step: i64) -> bool {
        let Some(uri) = self.audio.now_playing.as_ref().map(|t| t.uri.clone()) else { return false };
        let Some(Some(page)) = self.words_of(&uri) else { return false };
        let Page::Lyrics(l) = page.as_ref() else { return false };
        if l.sync_type == "UNSYNCED" {
            return false;
        }
        if ctx.time - self.v.line_start.stepped < STEP {
            return true;
        }
        let (at, offset) = (self.seek_from(ctx), self.extra.offset as i64);
        let Some(to) = next_line(l, at.saturating_add_signed(offset), step) else { return false };
        self.v.line_start.stepped = ctx.time;
        let by = to.saturating_add_signed(-offset) as i64 - at as i64;
        if by != 0 {
            self.seek_by(ctx, by)
        }
        true
    }
    /// Gets the lyrics that a held key goes by.
    pub fn ready_lines(&mut self) {
        if let Some(uri) = self.audio.now_playing.as_ref().map(|t| t.uri.clone()).filter(|u| u.starts_with("spotify:track:")) {
            self.ensure(&Route::Lyrics(uri))
        }
    }
    pub fn line_start_setting(&mut self, ui: &mut Ui) {
        if self.setting_switch(ui, tr("Go on from the start of the line"), !self.extra.goes_on_exactly) {
            self.extra.goes_on_exactly ^= true;
            self.save()
        }
        if self.v.settings_query.trim().is_empty() {
            ui.styled_text(tr("After a longer pause a song goes on from the start of the line or the bar."), TextStyle::new(14.).wrap(ui.available_width()), muted_color());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song() -> lyrics::Lyrics {
        let line = |start_ms, end_ms, words: &str| lyrics::LyricLine { start_ms, end_ms, words: words.into(), ..Default::default() };
        lyrics::Lyrics {
            sync_type: "LINE_SYNCED".into(),
            lines: vec![line(10_000, None, "One"), line(14_000, Some(16_000), "Two"), line(30_000, None, "♪"), line(40_000, None, "Three")],
            ..Default::default()
        }
    }

    #[test]
    fn a_line_counts_as_long_as_somebody_sings() {
        let l = song();
        let at = |ms| line_start(&l, ms);
        assert_eq!([at(9_000), at(10_000), at(13_900), at(14_100)], [None, Some(10_000), Some(10_000), Some(14_000)]);
        assert_eq!([at(17_000), at(18_000), at(33_000), at(90_000)], [Some(14_000), None, None, Some(40_000)]);
        assert_eq!(line_start(&lyrics::Lyrics { sync_type: "UNSYNCED".into(), ..l }, 12_000), None);
        let g = Grid { beats: vec![(100, false), (600, true), (1100, false), (1600, false), (2100, true)], wave: Vec::new() };
        assert_eq!([50, 599, 600, 2000, 9000].map(|ms| bar_start(&g, ms)), [None, None, Some(600), Some(600), Some(2100)]);
    }

    #[test]
    fn a_held_key_goes_from_line_to_line() {
        let l = song();
        assert_eq!([0, 10_000, 39_000, 40_000].map(|ms| next_line(&l, ms, 1)), [Some(10_000), Some(14_000), Some(40_000), None]);
        assert_eq!([41_000, 40_300, 14_000, 5_000].map(|ms| next_line(&l, ms, -1)), [Some(40_000), Some(30_000), Some(10_000), Some(0)]);
    }
}
