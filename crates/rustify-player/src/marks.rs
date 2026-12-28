//! Songs that begin or end elsewhere than they were recorded, because the listener has set that.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Nothing shorter is left of a song, in ms.
const LEAST: u64 = 1_000;

/// Where a song begins and ends for the listener, in ms. Zero is where it does so by itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mark {
    pub from: u32,
    pub to: u32,
}

/// The marks of songs, by their address.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Marks(pub BTreeMap<String, Mark>);

impl Marks {
    pub fn of(&self, uri: &str) -> Mark {
        self.0.get(uri).copied().unwrap_or_default()
    }
    pub fn set(&mut self, uri: &str, mark: Mark) {
        if mark == Mark::default() {
            self.0.remove(uri);
        } else {
            self.0.insert(uri.into(), mark);
        }
    }
    /// The part of a song of `length` ms that is played. What does not fit into it counts for nothing.
    pub fn part(&self, uri: &str, length: u64) -> (u64, u64) {
        let Mark { from, to } = self.of(uri);
        let to = if to == 0 || length > 0 && to as u64 > length { length } else { to as u64 };
        let from = from as u64;
        if from + LEAST <= to || to == 0 { (from, to) } else { (0, length) }
    }
    /// A blend from `a` to `b` that is over when `a` ends and brings in nothing from before `b` begins. It moves by
    /// whole bars, so that the beats of both still meet.
    pub(crate) fn fit(&self, mut blend: Blend, a: &str, b: &str) -> Blend {
        let (a, b) = (self.of(a), self.of(b));
        let bar = if blend.bars > 0 { blend.length_ms as f64 / blend.bars as f64 } else { 0. };
        // As many steps of `bar` as reach `way`, or just that where there are no bars.
        let steps = |way: u64, bar: f64| if bar >= 100. { ((way as f64 / bar).ceil() * bar).round() as u64 } else { way };
        if a.to > 0 {
            let last = (a.to as u64).saturating_sub(blend.length_ms);
            if blend.leave_ms > last {
                let moved = blend.leave_ms.saturating_sub(steps(blend.leave_ms - last, bar));
                blend.leave_ms = if moved > a.from as u64 { moved } else { last.max(a.from as u64) }
            }
        }
        if (b.from as u64) > blend.enter_ms {
            blend.enter_ms += steps(b.from as u64 - blend.enter_ms, bar * blend.speed as f64)
        }
        blend
    }
}

/// How the song that plays gets to its end.
#[derive(Default)]
pub(super) struct Ends {
    /// It was heard before its end. Whoever goes behind that by hand hears the rest.
    before: bool,
    /// The part that the output plays over and over.
    around: Option<(u64, u64)>,
}

impl Engine {
    /// Where a song begins, if that is not at its first moment.
    pub(super) fn start_of(&self, track: &Track) -> Option<u64> {
        if track.narration.is_some() {
            return None;
        }
        let (from, _) = self.queue.marks.part(&track.uri, track.duration_ms);
        if from > 0 { Some(from) } else { self.first_sound(track) }
    }
    pub(super) fn start_of_this(&self) -> u64 {
        self.state.now_playing.as_ref().and_then(|t| self.start_of(t)).unwrap_or(0)
    }
    /// Where a song ends, if somebody has set that.
    pub(super) fn own_end(&self, track: &Track) -> Option<u64> {
        let (_, to) = self.queue.marks.part(&track.uri, track.duration_ms);
        (track.narration.is_none() && to > 0 && (track.duration_ms == 0 || to < track.duration_ms)).then_some(to)
    }
    /// Whether the song that plays has come to the end that was set for it.
    pub(super) fn at_its_end(&mut self, pos: u64) -> bool {
        let Some(end) = self.state.ends_ms.filter(|_| self.state.ab_repeat == AbRepeat::Off && !self.state.mixing) else { return false };
        if pos < end {
            self.ends.before = true;
            return false;
        }
        // A song that is made longer may still go back from behind its end.
        !self.has_leaps_ahead() && std::mem::take(&mut self.ends.before) && self.state.is_playing()
    }
    pub(super) fn set_marks(&mut self, marks: Marks) {
        self.queue.marks = marks;
        // An end that is set to what is heard just now counts from the next time on.
        self.ends.before = false;
        self.show_skips();
        self.sync_queue_state();
        self.publish()
    }
    /// Has the output play the part over and over that was chosen. One that cannot do that is sent back by hand.
    pub(super) fn go_around(&mut self, pos: u64) {
        // Neither can a speaker in the network.
        let part = self.state.ab_repeat.bounds().filter(|_| !self.is_away());
        // It goes back without being told to, and those who show the place hear of it here.
        if part.is_some() && part == self.ends.around && self.state.is_playing() && pos + 100 < self.state.position_ms {
            let _ = self.accept_seek(pos, Ok(()), true);
            self.publish()
        }
        let Some(player) = self.player.as_ref().filter(|_| part != self.ends.around) else { return };
        player.go_around(part);
        self.ends.around = part
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blends::{blend, mix, play, title, until};

    fn marks(songs: &[(&Track, u32, u32)]) -> Marks {
        let mut m = Marks::default();
        for (t, from, to) in songs {
            m.set(&t.uri, Mark { from: *from, to: *to })
        }
        m
    }

    #[test]
    fn what_does_not_fit_into_a_song_counts_for_nothing() {
        let mut m = Marks::default();
        assert_eq!(m.part("a", 200_000), (0, 200_000));
        m.set("a", Mark { from: 42_000, to: 0 });
        assert_eq!((m.part("a", 200_000), m.part("a", 42_500), m.part("a", 0)), ((42_000, 200_000), (0, 42_500), (42_000, 0)));
        m.set("a", Mark { from: 42_000, to: 180_000 });
        assert_eq!((m.part("a", 200_000), m.part("a", 170_000)), ((42_000, 180_000), (42_000, 170_000)));
        m.set("a", Mark { from: 180_000, to: 42_000 });
        assert_eq!(m.part("a", 200_000), (0, 200_000));
        m.set("a", Mark::default());
        assert!(m.0.is_empty());
    }
    #[test]
    fn a_blend_moves_by_whole_bars_to_where_songs_begin_and_end() {
        let mut m = Marks::default();
        let b = Blend { leave_ms: 180_000, enter_ms: 1_000, length_ms: 8_000, bars: 4, speed: 1., ..Default::default() };
        assert_eq!(m.fit(b, "a", "b"), b);
        m.set("a", Mark { from: 0, to: 171_000 });
        m.set("b", Mark { from: 20_500, to: 0 });
        let moved = m.fit(b, "a", "b");
        assert_eq!((moved.leave_ms, moved.enter_ms), (162_000, 21_000));
        assert!((b.leave_ms - moved.leave_ms) % 2_000 == 0 && moved.leave_ms + 8_000 <= 171_000);
        // One without bars goes right there. One that leaves early enough stays.
        let plain = m.fit(Blend { bars: 0, ..b }, "a", "b");
        assert_eq!((plain.leave_ms, plain.enter_ms), (163_000, 20_500));
        assert_eq!(m.fit(Blend { leave_ms: 90_000, enter_ms: 30_000, ..b }, "a", "b"), Blend { leave_ms: 90_000, enter_ms: 30_000, ..b });
        // Never before the song has begun.
        m.set("a", Mark { from: 165_000, to: 171_000 });
        assert_eq!(m.fit(b, "a", "b").leave_ms, 165_000);
    }
    #[test]
    fn songs_begin_and_end_where_the_listener_wants() {
        let (player, tracks) = play(3);
        player.send(PlayerCommand::SetMarks(marks(&[(&tracks[0], 400, 1_500), (&tracks[1], 1_200, 0)])));
        player.play_context("Mix".into(), "spotify:playlist:p".into(), tracks.clone(), 0);
        let first = until(&player, "the first song", |s| title(s) == "a" && s.is_playing());
        assert!((400..700).contains(&first.position_ms), "{}", first.position_ms);
        assert_eq!(first.duration_ms, 3_000, "the bar still shows all of it");
        let mut most = 0;
        let second = until(&player, "the second one", |s| {
            if title(s) == "a" {
                most = most.max(s.position_ms)
            }
            title(s) == "b" && s.is_playing()
        });
        assert!((1_400..1_700).contains(&most), "{most}");
        assert!((1_200..1_500).contains(&second.position_ms) && second.finished_serial == first.finished_serial + 1);
        // Whoever goes behind the end by hand hears the rest, and Previous leads to its start.
        player.send(PlayerCommand::SetPaused(true));
        player.play_context("Mix".into(), "spotify:playlist:p".into(), tracks.clone(), 0);
        until(&player, "the first one again", |s| title(s) == "a" && s.is_playing());
        player.seek_ms(1_800);
        until(&player, "what is behind its end", |s| title(s) == "a" && s.position_ms > 2_200);
        player.seek_ms(0);
        until(&player, "what is before its start", |s| title(s) == "a" && s.position_ms < 300);
        player.previous();
        until(&player, "its start", |s| title(s) == "a" && (400..600).contains(&s.position_ms));
        player.set_repeat(RepeatMode::Track);
        let serial = player.snapshot().finished_serial;
        let again = until(&player, "its start once more", |s| s.finished_serial > serial && s.position_ms < 1_300);
        assert!(title(&again) == "a" && again.position_ms >= 400, "{}", again.position_ms);
    }
    #[test]
    fn a_mix_goes_over_before_the_end_that_was_set() {
        let (player, tracks) = play(0);
        player.send(PlayerCommand::SetMarks(marks(&[(&tracks[0], 0, 1_900), (&tracks[1], 900, 0)])));
        player.send(mix(&tracks[..2]));
        // The blend takes 0.8 seconds.
        until(&player, "the shorter song", |s| s.duration_ms == 1_100);
        let over = until(&player, "the blend", |s| s.mixing);
        assert!(title(&over) == "b" && (900..1_300).contains(&over.position_ms), "{}", over.position_ms);
        assert_eq!(blend(1_500).leave_ms, 1_500);
    }
    #[test]
    fn a_part_that_is_chosen_at_once_goes_around() {
        let (player, _) = play(0);
        let state = player.snapshot();
        let span = |a, b| PlayerCommand::SetAbRepeat { generation: state.playback_generation, action: AbRepeatAction::Span { start_ms: a, end_ms: b } };
        player.send(span(1_000, 1_600));
        until(&player, "the part", |s| s.ab_repeat.bounds() == Some((1_000, 1_600)) && s.position_ms >= 1_000);
        let mut last = 1_000;
        let mut rounds = 0;
        until(&player, "three rounds", |s| {
            assert!((1_000..1_600).contains(&s.position_ms) && s.is_playing(), "{}", s.position_ms);
            rounds += (s.position_ms + 300 < last) as u32;
            last = s.position_ms;
            rounds == 3
        });
        // Its ends move without a jump, as long as the song is between them.
        player.send(PlayerCommand::SeekMs(1_200));
        until(&player, "the middle", |s| (1_200..1_300).contains(&s.position_ms));
        player.send(span(1_100, 2_000));
        let moved = until(&player, "the longer part", |s| s.ab_repeat.bounds() == Some((1_100, 2_000)));
        assert!(moved.position_ms >= 1_200, "{}", moved.position_ms);
        player.send(PlayerCommand::SetAbRepeat { generation: state.playback_generation, action: AbRepeatAction::Clear });
        until(&player, "the rest", |s| s.position_ms > 2_300);
    }
}
