//! The icon: two laptops as two halves. Together they are one piece, and nothing else says that all is the same.
//! What is not the same is yellow. Shape and colour both say how things are.
use crate::view::Look;

const YELLOW: [u8; 3] = [244, 207, 69];
const RED: [u8; 3] = [229, 72, 77];

#[derive(Clone, Copy)]
enum Fill {
    Ink,
    Edge,
    Colour([u8; 3]),
}
/// Where a half is in a square of 16, which of its sides is round, and what it is made of.
struct Half(f32, f32, f32, f32, Fill);

fn halves(look: Look) -> Vec<Half> {
    use Fill::*;
    let two = |a, b| vec![Half(0., 4., 7., 12., a), Half(9., 4., 16., 12., b)];
    match look {
        Look::Safe => vec![Half(0., 4., 16., 12., Ink)],
        Look::Busy => two(Ink, Colour(YELLOW)),
        Look::Ask => two(Colour(YELLOW), Colour(YELLOW)),
        Look::Away => two(Ink, Edge),
        Look::Stopped => two(Edge, Edge),
        // They do not meet.
        Look::Wrong => vec![Half(0., 2., 7., 10., Colour(RED)), Half(9., 6., 16., 14., Colour(RED))],
    }
}
/// How far inside the half a point is, in the same measure. Below zero: outside.
fn inside(&Half(x0, y0, x1, y1, _): &Half, x: f32, y: f32) -> f32 {
    let round = |outer: bool| if outer { 2.5 } else { 0.8 };
    let r = if x < (x0 + x1) / 2. { round(x0 == 0.) } else { round(x1 == 16.) };
    let (dx, dy) = ((x - (x0 + x1) / 2.).abs() - (x1 - x0) / 2. + r, (y - (y0 + y1) / 2.).abs() - (y1 - y0) / 2. + r);
    r - dx.max(0.).hypot(dy.max(0.)) - dx.max(dy).min(0.)
}
/// `size` times `size` points of red, green, blue and how opaque they are, from the top left. `light`: the bar is light.
pub fn draw(look: Look, size: u32, light: bool) -> Vec<u8> {
    let (sub, ink) = (4, if light { [27, 27, 29] } else { [255; 3] });
    let halves = halves(look);
    // The edges are where the screen's points are, or the halves would be blurred.
    let whole = |v: f32| (v * size as f32 / 16.).round() * 16. / size as f32;
    let halves: Vec<Half> = halves.into_iter().map(|Half(a, b, c, d, f)| Half(whole(a), whole(b), whole(c), whole(d), f)).collect();
    let line = whole(1.).max(16. / size as f32) * 1.01;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for i in 0..size * size {
        let (mut sum, mut seen) = ([0u32; 3], 0);
        for s in 0..sub * sub {
            let at = |v: u32, s: u32| (v as f32 + (s as f32 + 0.5) / sub as f32) * 16. / size as f32;
            let (x, y) = (at(i % size, s % sub), at(i / size, s / sub));
            let Some((half, deep)) = halves.iter().map(|h| (h, inside(h, x, y))).find(|h| h.1 > 0.) else { continue };
            let colour = match half.4 {
                Fill::Ink => ink,
                Fill::Edge if deep < line => ink,
                Fill::Edge => continue,
                // On a light bar yellow needs an edge to be seen.
                Fill::Colour(_) if light && deep < line => ink,
                Fill::Colour(c) => c,
            };
            seen += 1;
            (0..3).for_each(|c| sum[c] += colour[c] as u32)
        }
        out.extend(sum.map(|c| (c / seen.max(1)) as u8));
        out.push((seen * 255 / (sub * sub)) as u8)
    }
    out
}
