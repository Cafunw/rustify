//! How well two songs go after each other by tempo and key, and an order of a whole list in which most of them do.
//! What it calls a fit is what [`crate::mix::plan`] can bring together.
use crate::mix::Tempo;
use std::collections::{HashMap, VecDeque};

/// How far apart two tempos can be, in octaves, so that the beats can still be brought together: 8 percent, the
/// slower one against the faster and the other way round.
const REACH: f32 = 0.11104;
/// Less than this is no improvement but the end of what the numbers can say.
const LITTLE: f32 = 1e-3;
/// How many songs that go well with a song are tried next to it.
const NEAR: usize = 10;

/// How one song goes over into another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    /// 0 when the second goes on like the first, and more the less they have in common.
    pub cost: f32,
    /// Whether the beats of one can fall on those of the other.
    pub beats: bool,
    /// Steps between their keys on the Camelot wheel. `None` when one of them has no key.
    pub keys: Option<u8>,
}
impl Fit {
    /// Whether tempo and key both fit.
    pub fn good(&self) -> bool {
        self.beats && self.keys.is_some_and(|k| k < 2)
    }
}
#[derive(Clone, Copy)]
struct Node {
    /// The tempo, in octaves.
    beat: f32,
    /// Place on the wheel, and whether it is on its outer ring.
    key: Option<(u8, bool)>,
    /// Which song it is. The same one twice in a row is no transition.
    song: u32,
}
fn wheel(key: &str) -> Option<(u8, bool)> {
    let n = key.trim_end_matches(['A', 'B']).parse().ok().filter(|n| (1..=12).contains(n))?;
    Some((n, key.ends_with('B')))
}
impl Node {
    fn new(t: &Tempo, song: u32) -> Self {
        Self { beat: t.bpm.max(1.).log2(), key: wheel(&t.key), song }
    }
    fn fit(&self, o: &Self) -> Fit {
        // Twice and half the tempo have their beats in the same places, but they do not feel the same.
        let apart = (self.beat - o.beat).abs();
        let folded = (apart - apart.round().min(1.)).abs();
        let x = folded / REACH;
        let beats = x <= 1.;
        let tempo = if beats { 0.6 * x } else { 1.5 + 0.25 * (x - 1.).min(8.) } + if apart > 0.5 { 0.2 } else { 0. };
        let keys = self.key.zip(o.key).map(|((a, outer), (b, other))| {
            let round = a.abs_diff(b).min(12 - a.abs_diff(b));
            round + (outer != other) as u8
        });
        let key = match keys {
            Some(0) => 0.,
            Some(1) => 0.1,
            Some(2) => 0.5,
            Some(3) => 0.8,
            Some(_) => 1.,
            None => 0.6,
        };
        Fit { cost: tempo + key, beats, keys }
    }
    fn cost(&self, o: &Self) -> f32 {
        self.fit(o).cost + if self.song == o.song { 4. } else { 0. }
    }
}
pub fn fit(a: &Tempo, b: &Tempo) -> Fit {
    Node::new(a, 0).fit(&Node::new(b, 1))
}

/// How many songs of these go well after the one before, and what all of the transitions cost together.
pub fn judge<'a>(songs: impl Iterator<Item = Option<&'a Tempo>>) -> (usize, f32) {
    let mut before = None;
    let (mut good, mut cost) = (0, 0.);
    for t in songs {
        if let Some((a, b)) = before.zip(t) {
            let fit = fit(a, b);
            good += fit.good() as usize;
            cost += fit.cost
        }
        before = t
    }
    (good, cost)
}

/// A way through all songs. It is closed by a place that is no song, which is the first one and never moves: what is
/// next to it are the ends of the list.
struct Way {
    nodes: Vec<Node>,
    /// The song that has to come first.
    first: Option<usize>,
    at: Vec<u32>,
    place: Vec<u32>,
    near: Vec<[u32; NEAR]>,
}
impl Way {
    fn cost(&self, a: usize, b: usize) -> f32 {
        match (a, b) {
            (0, o) | (o, 0) => if self.first == Some(o) { -1000. } else { 0. },
            _ => self.nodes[a - 1].cost(&self.nodes[b - 1]),
        }
    }
    /// Goes to the song that fits best each time.
    fn new(nodes: Vec<Node>, first: Option<usize>) -> Self {
        let n = nodes.len();
        let mut near = vec![[0; NEAR]; n + 1];
        for (i, node) in nodes.iter().enumerate() {
            let mut best = [(f32::MAX, 0u32); NEAR];
            for (j, other) in nodes.iter().enumerate().filter(|(j, _)| *j != i) {
                let c = node.cost(other);
                if c < best[NEAR - 1].0 {
                    let at = best.partition_point(|b| b.0 <= c);
                    best[at..].rotate_right(1);
                    best[at] = (c, j as u32 + 1)
                }
            }
            near[i + 1] = best.map(|b| b.1)
        }
        let slowest = || (0..n).min_by(|a, b| nodes[*a].beat.total_cmp(&nodes[*b].beat));
        let start = first.map(|f| f - 1).or_else(slowest);
        let mut left: Vec<usize> = (0..n).collect();
        let (mut at, mut next) = (vec![0], start);
        while let Some(i) = next {
            at.push(i as u32 + 1);
            left.swap_remove(left.iter().position(|l| *l == i).unwrap_or(0));
            next = left.iter().copied().min_by(|a, b| nodes[i].cost(&nodes[*a]).total_cmp(&nodes[i].cost(&nodes[*b])))
        }
        let mut place = vec![0; n + 1];
        at.iter().enumerate().for_each(|(p, i)| place[*i as usize] = p as u32);
        Self { nodes, first, at, place, near }
    }
    /// The song after `a`, or the one before it.
    fn beside(&self, a: usize, after: bool) -> usize {
        let (p, n) = (self.place[a] as usize, self.at.len());
        self.at[if after { (p + 1) % n } else { (p + n - 1) % n }] as usize
    }
    fn placed(&mut self, from: usize, to: usize) {
        for p in from..=to {
            self.place[self.at[p] as usize] = p as u32
        }
    }
    fn turn(&mut self, from: usize, to: usize) {
        self.at[from..=to].reverse();
        self.placed(from, to)
    }
    /// What could be next to `a`: an end of the list, and what goes well with it, best first.
    fn tries(&self, a: usize) -> impl Iterator<Item = usize> {
        let near = self.near[a];
        std::iter::once(0).chain(near.into_iter().map(|c| c as usize).filter(|c| *c != 0)).filter(move |c| *c != a)
    }
    /// Turns a part of the way round if that puts `a` next to a song it goes better with.
    fn cross(&mut self, a: usize) -> Option<[usize; 4]> {
        let last = self.at.len() - 1;
        for after in [true, false] {
            let b = self.beside(a, after);
            let old = self.cost(a, b);
            for c in self.tries(a) {
                let gain = old - self.cost(a, c);
                if gain <= LITTLE {
                    if c == 0 { continue } else { break }
                }
                let d = self.beside(c, after);
                if c == b || d == a || gain + self.cost(c, d) - self.cost(b, d) <= LITTLE {
                    continue;
                }
                let (i, j) = (self.place[a] as usize, self.place[c] as usize);
                let (low, high) = (i.min(j), i.max(j));
                match (after, low) {
                    (true, _) => self.turn(low + 1, high),
                    // The place that is no song stays where it is, so the other part is turned.
                    (false, 0) => self.turn(high, last),
                    (false, _) => self.turn(low, high - 1),
                }
                return Some([a, b, c, d]);
            }
        }
        None
    }
    /// Takes up to three songs from `a` on out, and puts them where `a` goes better.
    fn carry(&mut self, a: usize) -> Option<[usize; 5]> {
        if a == 0 {
            return None;
        }
        let n = self.at.len();
        for many in 0..3 {
            for forward in [true, false] {
                let i = self.place[a] as usize;
                let (from, to) = if forward { (i, i + many) } else { (i.wrapping_sub(many), i) };
                if from == 0 || from > i || to >= n || !forward && many == 0 {
                    continue;
                }
                let z = self.at[if forward { to } else { from }] as usize;
                let (p, q) = (self.at[from - 1] as usize, self.at[(to + 1) % n] as usize);
                let gain = self.cost(p, self.at[from] as usize) + self.cost(self.at[to] as usize, q) - self.cost(p, q);
                if gain <= LITTLE || p == q {
                    continue;
                }
                for c in self.tries(a) {
                    let first = self.cost(a, c);
                    if first >= gain - LITTLE {
                        if c == 0 { continue } else { break }
                    }
                    let at = self.place[c] as usize;
                    if (from..=to).contains(&at) {
                        continue;
                    }
                    for behind in [true, false] {
                        // There it is already.
                        if c == if behind { p } else { q } {
                            continue;
                        }
                        let d = self.beside(c, behind);
                        if gain - first - self.cost(z, d) + self.cost(c, d) <= LITTLE {
                            continue;
                        }
                        // In front of which place it goes. Before the first one is the end.
                        let slot = if behind { at + 1 } else if at == 0 { n } else { at };
                        let (len, seg) = (to + 1 - from, if slot > to {
                            self.at[from..slot].rotate_left(to + 1 - from);
                            slot - (to + 1 - from)
                        } else {
                            self.at[slot..=to].rotate_right(to + 1 - from);
                            slot
                        });
                        if forward != behind {
                            self.at[seg..seg + len].reverse()
                        }
                        self.placed(from.min(slot), to.max(slot - 1));
                        return Some([a, z, p, q, c]);
                    }
                }
            }
        }
        None
    }
    fn better(&mut self) {
        let n = self.at.len();
        let mut waits: VecDeque<usize> = (1..n).collect();
        let mut waiting = vec![true; n];
        // It ends by itself, as each step makes it better. This is for what nobody thought of.
        let mut left = 60 * n;
        while let Some(a) = waits.pop_front().filter(|_| left > 0) {
            waiting[a] = false;
            loop {
                let ends = self.cross(a).map(|e| e.to_vec()).or_else(|| self.carry(a).map(|e| e.to_vec()));
                let Some(ends) = ends.filter(|_| left > 0) else { break };
                left -= 1;
                for e in ends.into_iter().filter(|e| *e != 0 && *e != a) {
                    if !std::mem::replace(&mut waiting[e], true) {
                        waits.push_back(e)
                    }
                }
            }
        }
    }
}
/// An order in which one song goes over into the next as well as these songs allow, as their places in `songs`: each one
/// with its address and what is known about it. What has no tempo goes to the end in the order it has. The song `first`
/// stays in front. It takes a while for thousands of them.
pub fn arrange(songs: &[(&str, Option<&Tempo>)], first: Option<usize>) -> Vec<usize> {
    let mut names: HashMap<&str, u32> = HashMap::new();
    let (mut nodes, mut from, mut rest) = (Vec::new(), Vec::new(), Vec::new());
    for (i, (uri, tempo)) in songs.iter().enumerate() {
        let new = names.len() as u32;
        match tempo {
            Some(t) => {
                nodes.push(Node::new(t, *names.entry(uri).or_insert(new)));
                from.push(i)
            }
            None if first != Some(i) => rest.push(i),
            None => (),
        }
    }
    let ahead = first.filter(|f| songs.get(*f).is_some_and(|s| s.1.is_none()));
    let pinned = first.and_then(|f| from.iter().position(|i| *i == f)).map(|p| p + 1);
    let mut way = Way::new(nodes, pinned);
    way.better();
    let mut order: Vec<usize> = way.at[1..].iter().map(|i| *i as usize - 1).collect();
    // Both directions are as good, and from slow to fast is how an evening goes.
    let beat = |n: Option<&usize>| n.map_or(0., |n| way.nodes[*n].beat);
    if pinned.is_none() && beat(order.first()) > beat(order.last()) {
        order.reverse()
    }
    ahead.into_iter().chain(order.into_iter().map(|n| from[n])).chain(rest).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempo(bpm: f32, key: &str) -> Tempo {
        Tempo { bpm, key: key.into(), color: None }
    }
    /// Songs that look like chance made them, the same ones each time.
    fn some(n: usize, spread: u32) -> Vec<Tempo> {
        let mut x = 12_345u32;
        let mut next = move |m: u32| {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (x >> 16) % m
        };
        (0..n).map(|_| tempo(80. + next(spread) as f32 + next(10) as f32 * 0.1, &format!("{}{}", next(12) + 1, ["A", "B"][next(2) as usize]))).collect()
    }
    fn fits(all: &[Tempo], order: &[usize]) -> usize {
        order.windows(2).filter(|w| fit(&all[w[0]], &all[w[1]]).good()).count()
    }
    fn total(all: &[Tempo], order: &[usize]) -> f32 {
        order.windows(2).map(|w| fit(&all[w[0]], &all[w[1]]).cost).sum()
    }
    #[test]
    fn a_fit_is_what_the_beats_and_the_wheel_allow() {
        let of = |a: (f32, &str), b: (f32, &str)| fit(&tempo(a.0, a.1), &tempo(b.0, b.1));
        for (a, b, good) in [
            ((124., "8A"), (124., "8A"), true),
            ((124., "8A"), (126., "9A"), true),
            ((124., "8A"), (126., "8B"), true),
            ((124., "12A"), (124., "1A"), true),
            // Half the tempo has every second beat in the same place.
            ((140., "8A"), (70., "8A"), true),
            ((124., "8A"), (126., "9B"), false),
            ((124., "8A"), (126., "2A"), false),
            ((124., "8A"), (150., "8A"), false),
            ((124., "8A"), (124., ""), false),
        ] {
            assert_eq!((of(a, b).good(), of(b, a).good()), (good, good), "{a:?} {b:?}");
            assert_eq!(of(a, b).cost, of(b, a).cost, "{a:?} {b:?}");
        }
        assert_eq!(of((124., "8A"), (126., "2B")).keys, Some(7));
        assert_eq!(of((124., "8A"), (124., "?")).keys, None);
        assert!(of((100., "8A"), (108., "8A")).beats && !of((100., "8A"), (110., "8A")).beats);
        assert!(of((124., "8A"), (124., "8A")).cost < of((124., "8A"), (62., "8A")).cost);
        // What it promises is what the transition does.
        for (a, b) in [(100., 108.), (108., 100.), (124., 62.), (70., 140.), (100., 109.)] {
            let grid = crate::mix::Grid { beats: vec![(0, true)], wave: Vec::new() };
            let song = |bpm| crate::mix::Song { duration_ms: 180_000, bpm, grid: Some(&grid) };
            assert_eq!(crate::mix::beatmatchable(&song(a), &song(b)).is_some(), of((a, "8A"), (b, "8A")).beats, "{a} {b}")
        }
    }
    #[test]
    fn songs_get_an_order_in_which_they_fit() {
        for (n, spread) in [(2, 40), (7, 20), (40, 16), (40, 80), (400, 90), (3000, 100)] {
            let all = some(n, spread);
            let names: Vec<String> = (0..n).map(|i| i.to_string()).collect();
            let songs: Vec<(&str, Option<&Tempo>)> = names.iter().map(String::as_str).zip(all.iter().map(Some)).collect();
            let began = std::time::Instant::now();
            let order = arrange(&songs, None);
            println!("{n} songs: {:?}, {} of {} fit", began.elapsed(), fits(&all, &order), n - 1);
            let mut each = order.clone();
            each.sort_unstable();
            let own: Vec<usize> = (0..n).collect();
            assert_eq!(each, own, "all of them, once");
            assert!(total(&all, &order) <= total(&all, &own), "{n}");
            assert!(all[order[0]].bpm <= all[order[n - 1]].bpm, "{n}");
            if n >= 400 {
                assert!(fits(&all, &order) * 100 > n * 95, "{n}: {}", fits(&all, &order))
            }
            // No two songs that change places make it better.
            for i in 0..n.min(40) {
                for j in i + 1..n.min(40) {
                    let mut other = order.clone();
                    other.swap(i, j);
                    assert!(total(&all, &other) > total(&all, &order) - 0.1, "{n}: {i} and {j}")
                }
            }
            let kept = arrange(&songs, Some(n / 2));
            assert_eq!(kept[0], n / 2, "{n}: it stays in front");
            assert!(total(&all, &kept) <= total(&all, &order) + 6., "{n}")
        }
    }
    #[test]
    fn what_has_no_tempo_goes_to_the_end() {
        let all = [tempo(120., "8A"), tempo(90., "3B"), tempo(121., "8A"), tempo(92., "3B")];
        let songs = [("a", Some(&all[0])), ("x", None), ("b", Some(&all[1])), ("c", Some(&all[2])), ("y", None), ("d", Some(&all[3]))];
        assert_eq!(arrange(&songs, None), [2, 5, 0, 3, 1, 4]);
        assert_eq!(arrange(&songs, Some(3)), [3, 0, 5, 2, 1, 4]);
        assert_eq!(arrange(&songs, Some(4)), [4, 2, 5, 0, 3, 1], "also one without a tempo stays in front");
        assert_eq!(arrange(&[("x", None), ("y", None)], None), [0, 1]);
        assert!(arrange(&[], None).is_empty());
        // The same song does not come twice in a row where something else fits.
        let twice = [("a", Some(&all[0])), ("a", Some(&all[0])), ("c", Some(&all[2]))];
        assert_eq!(arrange(&twice, None)[1], 2)
    }
}
