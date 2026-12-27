//! Links as a pattern that a phone reads with its camera: a QR code of ISO 18004 in bytes, with the error correction
//! of level M. Ten versions are enough for every link that Spotify makes.
use super::*;

/// The error correction of each block, and how many blocks there are with how many bytes of data.
const BLOCKS: [(usize, &[(usize, usize)]); 10] = [
    (10, &[(1, 16)]),
    (16, &[(1, 28)]),
    (26, &[(1, 44)]),
    (18, &[(2, 32)]),
    (24, &[(2, 43)]),
    (16, &[(4, 27)]),
    (18, &[(4, 31)]),
    (22, &[(2, 38), (2, 39)]),
    (22, &[(3, 36), (2, 37)]),
    (26, &[(4, 43), (1, 44)]),
];
/// Empty modules around the pattern, without which it is hard to find.
const QUIET: usize = 4;

#[derive(Clone, Debug, PartialEq)]
pub struct Qr {
    pub size: usize,
    dark: Vec<bool>,
}
struct Sheet {
    size: usize,
    dark: Vec<bool>,
    /// Where nothing of the message goes.
    taken: Vec<bool>,
}
impl Sheet {
    fn set(&mut self, x: usize, y: usize, dark: bool) {
        let at = y * self.size + x;
        (self.dark[at], self.taken[at]) = (dark, true)
    }
    /// The squares in three corners, those that help against bent paper, and the two dotted lines.
    fn empty(version: usize) -> Self {
        let size = version * 4 + 17;
        let mut s = Self { size, dark: vec![false; size * size], taken: vec![false; size * size] };
        for i in 0..size {
            s.set(i, 6, i % 2 == 0);
            s.set(6, i, i % 2 == 0)
        }
        for (cx, cy) in [(3i32, 3i32), (size as i32 - 4, 3), (3, size as i32 - 4)] {
            for (dx, dy) in (-4..=4).flat_map(|y| (-4..=4).map(move |x| (x, y))) {
                let (x, y, far) = (cx + dx, cy + dy, i32::max(dx.abs(), dy.abs()));
                if (0..size as i32).contains(&x) && (0..size as i32).contains(&y) {
                    s.set(x as usize, y as usize, far != 2 && far != 4)
                }
            }
        }
        let last = size - 7;
        let middle = version >= 7;
        let spots: Vec<usize> = if version == 1 { Vec::new() } else if middle { vec![6, last.div_ceil(2) + 3, last] } else { vec![6, last] };
        for (&x, &y) in spots.iter().flat_map(|y| spots.iter().map(move |x| (x, y))) {
            if (x, y) == (6, 6) || (x, y) == (6, last) || (x, y) == (last, 6) {
                continue;
            }
            for (dx, dy) in (0..5).flat_map(|y| (0..5).map(move |x| (x, y))) {
                let far = usize::max(dx.max(4 - dx), dy.max(4 - dy)) - 2;
                s.set(x + dx - 2, y + dy - 2, far != 1)
            }
        }
        s.write_format(0);
        if version >= 7 {
            let mut rest = version as u32;
            for _ in 0..12 {
                rest = (rest << 1) ^ ((rest >> 11) * 0x1f25)
            }
            let bits = (version as u32) << 12 | rest;
            for i in 0..18 {
                let (a, b) = (size - 11 + i % 3, i / 3);
                let dark = bits >> i & 1 == 1;
                s.set(a, b, dark);
                s.set(b, a, dark)
            }
        }
        s
    }
    /// Which mask is over the pattern, written twice.
    fn write_format(&mut self, mask: u32) {
        let mut rest = mask;
        for _ in 0..10 {
            rest = (rest << 1) ^ ((rest >> 9) * 0x537)
        }
        let bits = (mask << 10 | rest) ^ 0x5412;
        let of = |i: usize| bits >> i & 1 == 1;
        for i in 0..15 {
            let (x, y) = match i {
                0..=5 => (8, i),
                6 => (8, 7),
                7 => (8, 8),
                8 => (7, 8),
                _ => (14 - i, 8),
            };
            self.set(x, y, of(i));
            if i < 8 { self.set(self.size - 1 - i, 8, of(i)) } else { self.set(8, self.size - 15 + i, of(i)) }
        }
        self.set(8, self.size - 8, true)
    }
    /// The message goes up and down in lines of two, from the right.
    fn write(&mut self, message: &[u8]) {
        let (mut at, mut right) = (0, self.size as i32 - 1);
        while right >= 1 {
            if right == 6 {
                right = 5
            }
            let up = (right + 1) & 2 == 0;
            for n in 0..self.size {
                let y = if up { self.size - 1 - n } else { n };
                for x in [right as usize, right as usize - 1] {
                    if !self.taken[y * self.size + x] && at < message.len() * 8 {
                        self.dark[y * self.size + x] = message[at / 8] >> (7 - at % 8) & 1 == 1;
                        at += 1
                    }
                }
            }
            right -= 2
        }
    }
    fn mask(&mut self, mask: u32) {
        for (x, y) in (0..self.size).flat_map(|y| (0..self.size).map(move |x| (x, y))) {
            let flip = match mask {
                0 => (x + y) % 2 == 0,
                1 => y % 2 == 0,
                2 => x % 3 == 0,
                3 => (x + y) % 3 == 0,
                4 => (x / 3 + y / 2) % 2 == 0,
                5 => x * y % 2 + x * y % 3 == 0,
                6 => (x * y % 2 + x * y % 3) % 2 == 0,
                _ => ((x + y) % 2 + x * y % 3) % 2 == 0,
            };
            let at = y * self.size + x;
            self.dark[at] ^= flip && !self.taken[at]
        }
    }
    /// How hard the pattern is to read.
    fn cost(&self) -> usize {
        let (n, at) = (self.size, |x: usize, y: usize| self.dark[y * self.size + x]);
        let mut cost = 0;
        for turned in [false, true] {
            for y in 0..n {
                let line: Vec<bool> = (0..n).map(|x| if turned { at(y, x) } else { at(x, y) }).collect();
                cost += line.chunk_by(|a, b| a == b).map(|run| if run.len() >= 5 { run.len() - 2 } else { 0 }).sum::<usize>();
                // What looks like one of the squares in the corners.
                const CORNER: [bool; 7] = [true, false, true, true, true, false, true];
                for i in 0..=n - 7 {
                    let empty = |mut all: std::ops::Range<i32>| all.all(|i| i < 0 || i >= n as i32 || !line[i as usize]);
                    let i32 = i as i32;
                    if line[i..i + 7] == CORNER && (empty(i32 - 4..i32) || empty(i32 + 7..i32 + 11)) {
                        cost += 40
                    }
                }
            }
        }
        for (x, y) in (0..n - 1).flat_map(|y| (0..n - 1).map(move |x| (x, y))) {
            let c = at(x, y);
            cost += if at(x + 1, y) == c && at(x, y + 1) == c && at(x + 1, y + 1) == c { 3 } else { 0 }
        }
        let dark = self.dark.iter().filter(|d| **d).count() * 20;
        cost + dark.abs_diff(n * n * 10) / (n * n) * 10
    }
}

/// Multiplies in the field that the error correction counts in.
fn times(a: u8, b: u8) -> u8 {
    (0..8).rev().fold(0u8, |z, i| (z << 1) ^ (if z & 0x80 != 0 { 0x1d } else { 0 }) ^ (if b >> i & 1 == 1 { a } else { 0 }))
}
/// The `n` bytes with which the others can be put right again.
fn correction(data: &[u8], n: usize) -> Vec<u8> {
    let mut by = vec![0u8; n];
    by[n - 1] = 1;
    let mut root = 1;
    for _ in 0..n {
        for i in 0..n {
            by[i] = times(by[i], root) ^ by.get(i + 1).copied().unwrap_or(0)
        }
        root = times(root, 2)
    }
    let mut rest = vec![0u8; n];
    for d in data {
        let k = d ^ rest[0];
        rest.rotate_left(1);
        rest[n - 1] = 0;
        for (r, b) in rest.iter_mut().zip(&by) {
            *r ^= times(*b, k)
        }
    }
    rest
}
/// The bytes of `text` for this version in the order in which they are written, if it has the room.
fn message(text: &[u8], version: usize) -> Option<Vec<u8>> {
    let (extra, blocks) = BLOCKS[version - 1];
    let room: usize = blocks.iter().map(|(n, k)| n * k).sum();
    let mut bits: Vec<bool> = Vec::new();
    let mut put = |v: usize, n: usize| bits.extend((0..n).rev().map(|i| v >> i & 1 == 1));
    put(4, 4);
    put(text.len(), if version < 10 { 8 } else { 16 });
    for b in text {
        put(*b as usize, 8)
    }
    if bits.len() > room * 8 || version < 10 && text.len() > 255 {
        return None;
    }
    bits.resize((bits.len() + 4).min(room * 8).div_ceil(8) * 8, false);
    let mut data: Vec<u8> = bits.chunks(8).map(|c| c.iter().fold(0, |b, on| b << 1 | *on as u8)).collect();
    data.extend([0xec, 0x11].into_iter().cycle().take(room - data.len()));
    let mut rest = &data[..];
    let parts: Vec<&[u8]> = blocks.iter().flat_map(|&(n, k)| std::iter::repeat_n(k, n)).map(|k| {
        let (part, more) = rest.split_at(k);
        rest = more;
        part
    }).collect();
    let fixes: Vec<Vec<u8>> = parts.iter().map(|p| correction(p, extra)).collect();
    let longest = parts.iter().map(|p| p.len()).max()?;
    let mut out: Vec<u8> = (0..longest).flat_map(|i| parts.iter().filter_map(move |p| p.get(i).copied())).collect();
    out.extend((0..extra).flat_map(|i| fixes.iter().map(move |f| f[i])));
    Some(out)
}

impl Qr {
    /// The pattern for `text`, or nothing when it is too long for one.
    pub fn of(text: &str) -> Option<Self> {
        let (version, message) = (1..=BLOCKS.len()).find_map(|v| Some((v, message(text.as_bytes(), v)?)))?;
        let mut sheet = Sheet::empty(version);
        sheet.write(&message);
        let mut cost = |mask| {
            sheet.mask(mask);
            sheet.write_format(mask);
            let cost = sheet.cost();
            sheet.mask(mask);
            cost
        };
        let best = (0..8).min_by_key(|m| cost(*m))?;
        sheet.mask(best);
        sheet.write_format(best);
        Some(Self { size: sheet.size, dark: sheet.dark })
    }
    /// The dark parts, line by line: where they begin and how long they are.
    fn runs(&self) -> impl Iterator<Item = (usize, usize, usize)> + '_ {
        self.dark.chunks(self.size).enumerate().flat_map(|(y, line)| {
            let mut x = 0;
            line.chunk_by(|a, b| a == b).filter_map(move |run| {
                x += run.len();
                run[0].then_some((x - run.len(), y, run.len()))
            })
        })
    }
    /// Draws it into the middle of `a`, dark on white in every look, because a camera needs that. Its modules are whole
    /// pixels, or there would be seams between them.
    pub fn draw(&self, ui: &mut Ui, a: Rect, corner: f32) {
        let scale = ui.ctx.pixels_per_point;
        let whole = a.width().min(a.height());
        let module = ((whole * scale) / (self.size + 2 * QUIET) as f32).floor().max(1.) / scale;
        let size = module * self.size as f32;
        let at = |v: f32| (v * scale).round() / scale;
        let (x0, y0) = (at(a.center().x - size * 0.5), at(a.center().y - size * 0.5));
        on_color(ui, |ui| {
            let mut p = ui.painter();
            p.fill(a, corner, Color::WHITE);
            for (x, y, n) in self.runs() {
                p.fill(rect(x0 + x as f32 * module, y0 + y as f32 * module, n as f32 * module, module), 0., Color::BLACK)
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(q: &Qr) -> Vec<String> {
        q.dark.chunks(q.size).map(|l| l.iter().map(|d| if *d { '#' } else { '.' }).collect()).collect()
    }
    /// The bytes of a pattern, read back with its own mask.
    fn read(q: &Qr) -> Vec<u8> {
        let version = (q.size - 17) / 4;
        let sheet = Sheet::empty(version);
        let bits: u32 = (0..15).map(|i| match i {
            0..=5 => (8, i),
            6 => (8, 7),
            7 => (8, 8),
            8 => (7, 8),
            _ => (14 - i, 8),
        }).enumerate().map(|(i, (x, y))| (q.dark[y * q.size + x] as u32) << i).sum();
        let format = (bits ^ 0x5412) >> 10;
        assert_eq!(format >> 3, 0, "level M");
        let mut open = Sheet { size: q.size, dark: q.dark.clone(), taken: sheet.taken };
        open.mask(format & 7);
        let (mut out, mut right) = (Vec::new(), q.size as i32 - 1);
        while right >= 1 {
            right -= (right == 6) as i32;
            for n in 0..q.size {
                let y = if (right + 1) & 2 == 0 { q.size - 1 - n } else { n };
                for x in [right as usize, right as usize - 1] {
                    if !open.taken[y * q.size + x] {
                        out.push(open.dark[y * q.size + x])
                    }
                }
            }
            right -= 2
        }
        out.chunks_exact(8).map(|c| c.iter().fold(0, |b, on| b << 1 | *on as u8)).collect()
    }
    #[test]
    fn a_link_fits_into_the_smallest_pattern_with_the_room() {
        for (long, size) in [(1, 21), (14, 21), (15, 25), (62, 33), (63, 37), (122, 45), (152, 49), (180, 53), (213, 57)] {
            assert_eq!(Qr::of(&"a".repeat(long)).map(|q| q.size), Some(size), "{long}");
        }
        assert_eq!(Qr::of(&"a".repeat(214)), None);
    }
    #[test]
    fn what_is_written_can_be_read_again() {
        for long in [3, 40, 61, 100, 150, 180, 200] {
            let text: String = "https://open.spotify.com/socialsession/3vYQ7fKq2Lw9ZbT1xAa?si=0f3a9b".chars().cycle().take(long).collect();
            let q = Qr::of(&text).unwrap();
            let version = (q.size - 17) / 4;
            let bytes = read(&q);
            assert_eq!(&bytes[..], &message(text.as_bytes(), version).unwrap()[..], "{long}");
            // Each block with its correction has no rest at any of the roots.
            let (extra, blocks) = BLOCKS[version - 1];
            let sizes: Vec<usize> = blocks.iter().flat_map(|&(n, k)| std::iter::repeat_n(k, n)).collect();
            let room: usize = sizes.iter().sum();
            for (b, k) in sizes.iter().enumerate() {
                let short = sizes[0];
                let at = |i: usize| if i < short { i * sizes.len() + b } else { short * sizes.len() + b - sizes.iter().filter(|s| **s == short).count() };
                let whole: Vec<u8> = (0..*k).map(at).chain((0..extra).map(|i| room + i * sizes.len() + b)).map(|i| bytes[i]).collect();
                let mut root = 1;
                for _ in 0..extra {
                    assert_eq!(whole.iter().fold(0, |sum, w| times(sum, root) ^ w), 0, "block {b} of {long}");
                    root = times(root, 2)
                }
            }
        }
    }
    #[test]
    fn a_pattern_has_its_squares_and_dotted_lines() {
        let q = Qr::of("Rustify").unwrap();
        let all = lines(&q);
        for (y, line) in ["#######", "#.....#", "#.###.#", "#.###.#", "#.###.#", "#.....#", "#######"].iter().enumerate() {
            assert!(all[y].starts_with(line) && all[y].ends_with(line) && all[y + 14].starts_with(line), "{y}: {all:?}");
        }
        assert_eq!(&all[6][7..14], ".#.#.#.");
        assert_eq!(q.runs().map(|(_, _, n)| n).sum::<usize>(), q.dark.iter().filter(|d| **d).count());
    }
}
