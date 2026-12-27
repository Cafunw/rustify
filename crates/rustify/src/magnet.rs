//! While a song is carried over a list that is mixed, the gaps between the rows tell where it goes well: one whose
//! neighbours fit in tempo and key opens wide and draws the plate a little, and one where they clash stays narrow. Held
//! still over a gap, the song is heard going over from the one above it. It is a hint: the song goes where it is let go.
use super::*;
use library::{Carried, Rows};
use rustify_core::{
    mix::Tempo,
    order::{fit, Fit},
};

/// The gap that the songs are held over.
pub struct Magnet {
    slot: usize,
    /// The frame it was seen in last. Without a new one the songs are somewhere else.
    frame: u64,
    /// How much it draws, from 0 to 1.
    pull: f32,
    /// Where it is, from the top of the window.
    y: f32,
    /// Why: tempos and keys of the song and of the neighbour that fits worst.
    says: String,
    /// What is heard: the two songs that would follow each other, and the list.
    pair: Option<([Track; 2], String)>,
    /// Where the pointer rests, and since when.
    rests: (Vec2, f64),
    listens: Listens,
}
#[derive(Clone, Copy, PartialEq)]
enum Listens {
    /// Until the pointer has rested for long enough.
    Not,
    Now,
    /// It was heard, or cannot be.
    Done,
}
/// How long the pointer has to rest until the beats are asked for, until the transition is heard, and until nobody waits
/// for the beats any more.
const ASKS: f64 = 0.3;
const HEARS: f64 = 0.9;
const GIVES_UP: f64 = 5.;

/// What the plate says about the way from one song into the other.
fn says(a: &Tempo, b: &Tempo, fit: Fit) -> String {
    let [from, to] = [a, b].map(|t| (t.bpm.round() as u32).to_string());
    let tempo = if from == to { tf("{bpm} BPM", &[("bpm", &from)]) } else { tf("{from} to {to} BPM", &[("from", &from), ("to", &to)]) };
    let key = match fit.keys {
        _ if !fit.beats => tr("tempos clash"),
        Some(0) => tr("same key"),
        Some(1) => tr("keys fit"),
        Some(_) => tr("keys clash"),
        None => return tempo,
    };
    format!("{tempo}, {key}")
}
/// How much a gap draws, by how well the song goes with each of its neighbours. `None` where one is not known.
fn pull(sides: &[Option<Fit>]) -> f32 {
    let known = || sides.iter().flatten();
    if known().next().is_none() || known().any(|f| !f.beats) {
        return 0.;
    }
    if sides.iter().all(|f| f.is_some_and(|f| f.good())) { 1. } else if known().any(Fit::good) { 0.4 } else { 0.15 }
}
impl Magnet {
    /// How far row `i` makes room for this gap. What fits is told by the width, not by a colour alone.
    pub fn way(&self, i: usize) -> f32 {
        let (up, far) = if i < self.slot { (-1., self.slot - 1 - i) } else { (1., i - self.slot) };
        up * match css::skin() {
            // It bulges: the rows next to it go furthest.
            Skin::Glass => (1.5 + 11.5 * self.pull) / (1. + 0.3 * far as f32),
            Skin::Spotify => 8. * self.pull,
            Skin::Apple => 1.5 + 8.5 * self.pull,
        }
    }
    pub fn opens() -> Tuning {
        match css::skin() {
            Skin::Glass => Tuning::new(0.38, 0.5),
            Skin::Spotify => Tuning::new(0.14, 1.),
            Skin::Apple => Tuning::new(0.6, 1.),
        }
    }
}
impl Desk {
    /// The gap that the songs are over in this frame, if it can tell something.
    pub fn magnet(&self, ctx: &Context) -> Option<&Magnet> {
        self.v.magnet.as_ref().filter(|m| m.frame == ctx.frame)
    }
    /// The songs are held over the gap in front of row `slot` of `list`, which is at `y`.
    pub fn over_gap(&mut self, ctx: &mut Context, list: &Rows, songs: &Carried, slot: usize, y: f32) {
        let mixes = self.mixes(list.uri);
        let Some(uids) = list.own.map(|l| &l.uids).filter(|_| mixes || self.sees_tempos(list)) else { return };
        let stays = |i: &usize| uids.get(*i).is_some_and(|u| !songs.rows.contains(u));
        let above = (0..slot.min(uids.len())).rev().find(stays).and_then(|i| list.tracks.get(i));
        let below = (slot..uids.len()).find(stays).and_then(|i| list.tracks.get(i));
        let (Some(first), Some(last)) = (songs.tracks().first(), songs.tracks().last()) else { return };
        // Of each side the songs in the order they are heard in.
        let sides = [above.map(|a| [a, first]), below.map(|b| [last, b])];
        let of = |p: &[&Track; 2]| {
            let [a, b] = p.map(|t| self.tempo(&t.uri));
            a.zip(b).map(|(a, b)| (a, b, fit(a, b)))
        };
        let known: Vec<_> = sides.iter().flatten().map(of).collect();
        let bad = |f: &Fit| f.cost + if f.good() { 0. } else { 10. };
        let Some((a, b, worst)) = known.iter().flatten().max_by(|x, y| bad(&x.2).total_cmp(&bad(&y.2))) else { return };
        let says = says(a, b, *worst);
        let pull = pull(&known.iter().map(|k| k.map(|k| k.2)).collect::<Vec<_>>());
        let pair = sides.iter().flatten().next().filter(|p| mixes && p.iter().all(|t| mixer::mixable(t)) && self.remote_target().is_none());
        let pair = pair.map(|p| (p.map(Track::clone), list.uri.to_owned()));
        let (now, p) = (ctx.time, ctx.input.pointer.unwrap_or_default());
        let old = self.v.magnet.take().filter(|m| m.slot == slot);
        if old.is_none() {
            self.hush()
        }
        let (rests, listens) = match old {
            Some(m) if (m.rests.0 - p).length() < 4. => (m.rests, m.listens),
            // What is heard already goes on while the hand trembles over the same gap.
            Some(m) => ((p, now), m.listens),
            None => ((p, now), Listens::Not),
        };
        self.v.magnet = Some(Magnet { slot, frame: ctx.frame, pull, y, says, pair, rests, listens });
        self.hear_gap(ctx)
    }
    /// Whether tempo or key are among the columns of the list.
    fn sees_tempos(&self, list: &Rows) -> bool {
        use columns::Column as C;
        [C::Tempo, C::Key].iter().any(|c| self.extra.columns[0].wants(*c, false)) && self.table_offers(list).iter().any(|c| c.0 == C::Tempo)
    }
    /// Plays the transition once the pointer has rested for long enough.
    fn hear_gap(&mut self, ctx: &mut Context) {
        let Some(mut m) = self.v.magnet.take() else { return };
        let rests = ctx.time - m.rests.1;
        if let Some((songs, list)) = m.pair.as_ref().filter(|_| m.listens == Listens::Not) {
            if rests < ASKS {
                ctx.request_repaint_after(Duration::from_secs_f64(ASKS - rests + 0.01))
            } else {
                // Without the beats it would be another transition than the one that comes later.
                let there = songs.iter().map(|t| self.grid(&t.uri).is_some()).fold(true, |all, one| all && one);
                if rests >= HEARS && there {
                    let chosen = self.chosen(list, &songs[0].uri, &songs[1].uri);
                    m.listens = Listens::Done;
                    if let Some(blend) = self.planned(songs.each_ref(), chosen.as_ref()) {
                        self.listen_pair(songs, blend);
                        m.listens = Listens::Now
                    }
                } else if rests > GIVES_UP {
                    m.listens = Listens::Done
                } else {
                    ctx.request_repaint_after(Duration::from_millis(40))
                }
            }
        }
        if m.listens == Listens::Now {
            ctx.request_repaint_after(Duration::from_millis(60))
        }
        self.v.magnet = Some(m)
    }
    /// Stops what a gap plays.
    fn hush(&mut self) {
        if self.v.magnet.as_ref().is_some_and(|m| m.listens == Listens::Now) {
            self.player.send(PlayerCommand::StopMixPreview)
        }
    }
    /// Forgets the gap once the songs are not over it any more, or were let go.
    pub fn leave_gap(&mut self, ctx: &Context) {
        if self.v.magnet.as_ref().is_some_and(|m| m.frame != ctx.frame || ctx.dragged_id().is_none()) {
            self.hush();
            self.v.magnet = None
        }
    }
    /// What the plate says over the gap, its sign, and whether the songs fit there.
    pub fn gap_says(&self, ctx: &Context) -> Option<(String, Icon, bool)> {
        let m = self.magnet(ctx)?;
        let fits = m.pull > 0.9;
        let sign = if m.listens == Listens::Now && self.local.mix_preview.is_some() { Icon::Volume } else if fits { Icon::Check } else { Icon::Wave };
        Some((m.says.clone(), sign, fits))
    }
    /// How far the plate in the hand leans towards the gap, and how much wider it is for its words.
    pub fn gap_lean(&self, ctx: &mut Context, plate: Rect) -> (f32, f32) {
        let (to, wide) = self.magnet(ctx).map_or((0., false), |m| (((m.y - plate.center().y) * 0.5).clamp(-9., 9.) * m.pull, true));
        let id = Id::new("magnet-lean");
        (ctx.animate(id, to, Magnet::opens()), ctx.animate_bool(id.with("wide"), wide, Tuning::SNAP).clamp(0., 1.))
    }
    /// How strongly the line in the gap is drawn.
    pub fn gap_swell(&self, ctx: &mut Context, id: Id) -> f32 {
        let to = self.magnet(ctx).map_or(0., |m| m.pull);
        ctx.animate(id, to, Magnet::opens()).max(0.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gap_draws_by_what_fits() {
        let t = |bpm, key: &str| Tempo { bpm, key: key.into(), color: None };
        let of = |a: &Tempo, b: &Tempo| Some(fit(a, b));
        let (a, near, same, off, far) = (t(124., "8A"), t(126., "9A"), t(124.3, "8A"), t(125., "2B"), t(98., "8A"));
        assert_eq!(pull(&[of(&a, &near), of(&near, &same)]), 1.);
        assert_eq!(pull(&[of(&a, &near)]), 1., "at the end of a list");
        assert!(pull(&[of(&a, &near), of(&near, &off)]) < 0.5);
        assert!(pull(&[of(&a, &near), None]) < 0.5, "one of them is not known");
        assert_eq!(pull(&[of(&a, &near), of(&near, &far)]), 0.);
        assert_eq!(pull(&[None, None]), 0.);
        let text = |a: &Tempo, b: &Tempo| says(a, b, fit(a, b));
        assert_eq!(text(&a, &near), "124 to 126 BPM, keys fit");
        assert_eq!(text(&a, &same), "124 BPM, same key");
        assert_eq!(text(&a, &off), "124 to 125 BPM, keys clash");
        assert_eq!(text(&a, &far), "124 to 98 BPM, tempos clash");
        assert_eq!(text(&a, &t(124., "")), "124 BPM")
    }
}
