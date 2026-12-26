//! The hand that holds something. Windows has no such pointer of its own, only an arrow or a cross.
use crate::geometry::{Vec2, vec2};

/// Width and height of the picture in points.
const SIZE: f32 = 24.0;
/// The point between the fingers that is on what they hold.
const HOLD: Vec2 = vec2(10.0, 7.0);
/// The four fingers from left to right: their middle and their upper end.
const FINGERS: [Vec2; 4] = [vec2(6.2, 5.6), vec2(9.0, 4.6), vec2(11.8, 4.9), vec2(14.4, 6.2)];

/// Distance from `p` to a box around `c` with round corners, less than 0 inside.
fn block(p: Vec2, c: Vec2, half: Vec2, r: f32) -> f32 {
    let (x, y) = ((p.x - c.x).abs() - half.x + r, (p.y - c.y).abs() - half.y + r);
    vec2(x.max(0.0), y.max(0.0)).length() + x.max(y).min(0.0) - r
}
/// Distance from `p` to the line from `a` to `b`.
fn line(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let (ap, ab) = (p - a, b - a);
    (ap - ab * (ap.dot(ab) / ab.dot(ab)).clamp(0.0, 1.0)).length()
}
/// Distance to the outline of the hand and to the folds between its fingers.
fn shape(p: Vec2) -> (f32, f32) {
    let palm = block(p, vec2(10.4, 12.9), vec2(5.6, 4.9), 3.6);
    let thumb = line(p, vec2(4.3, 10.9), vec2(6.6, 13.6)) - 1.7;
    let fingers = FINGERS.iter().map(|f| block(p, vec2(f.x, (f.y + 13.0) * 0.5), vec2(1.55, (13.0 - f.y) * 0.5), 1.5));
    let folds = FINGERS.windows(2).map(|f| {
        let x = (f[0].x + f[1].x) * 0.5;
        line(p, vec2(x, f[0].y.max(f[1].y) + 0.6), vec2(x, 9.4)) - 0.35
    });
    (fingers.fold(palm.min(thumb), f32::min), folds.fold(f32::MAX, f32::min))
}
/// The hand in RGBA at `scale` pixels per point, its width and height, and the pixel that points.
pub(crate) fn picture(scale: f32) -> (Vec<u8>, u16, [u16; 2]) {
    let n = (SIZE * scale).round().clamp(16.0, 128.0) as u16;
    let k = f32::from(n) / SIZE;
    let mut pixels = Vec::with_capacity(usize::from(n) * usize::from(n) * 4);
    for y in 0..n {
        for x in 0..n {
            let (outline, folds) = shape(vec2(f32::from(x) + 0.5, f32::from(y) + 0.5) * (1.0 / k));
            let within = |d: f32| (0.5 - d * k).clamp(0.0, 1.0);
            // White with a black edge, like the other pointers.
            let white = within(outline) * (1.0 - within(folds));
            let there = within(outline - 1.0);
            let level = if there > 0.0 { (white / there).min(1.0) } else { 0.0 };
            let level = (level * 255.0).round() as u8;
            pixels.extend([level, level, level, (there * 255.0).round() as u8]);
        }
    }
    (pixels, n, [(HOLD.x * k) as u16, (HOLD.y * k) as u16])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hand_fits_its_picture_and_holds_at_a_finger() {
        for scale in [1.0, 1.25, 1.5, 2.0, 3.0] {
            let (pixels, n, [x, y]) = picture(scale);
            let n = usize::from(n);
            let alpha = |x: usize, y: usize| pixels[(y * n + x) * 4 + 3];
            assert_eq!(pixels.len(), n * n * 4);
            assert!((0..n).all(|i| [alpha(i, 0), alpha(i, n - 1), alpha(0, i), alpha(n - 1, i)] == [0; 4]), "{scale}: cut off");
            assert_eq!(alpha(x.into(), y.into()), 255, "{scale}");
            let side = n as u16;
            assert!(winit::window::CustomCursor::from_rgba(pixels, side, side, x, y).is_ok(), "{scale}");
        }
    }
}
