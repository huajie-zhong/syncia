//! The icon, drawn for the size that the screen needs. Shape and colour both say how things are.
use crate::view::Look;

type P = (f32, f32);
/// Distance to a line from `a` to `b`.
fn line(p: P, a: P, b: P) -> f32 {
    let (d, e) = ((b.0 - a.0, b.1 - a.1), (p.0 - a.0, p.1 - a.1));
    let t = ((e.0 * d.0 + e.1 * d.1) / (d.0 * d.0 + d.1 * d.1)).clamp(0., 1.);
    (e.0 - t * d.0).hypot(e.1 - t * d.1)
}
fn lines(p: P, points: &[P]) -> f32 {
    points.windows(2).map(|w| line(p, w[0], w[1])).fold(9., f32::min)
}
pub fn colour(look: Look) -> [u8; 3] {
    match look {
        Look::Safe => [22, 138, 74],
        Look::Busy => [31, 111, 214],
        Look::Ask => [196, 104, 0],
        Look::Wrong => [200, 43, 43],
        Look::Away | Look::Stopped => [107, 114, 128],
    }
}
/// The white sign: how far `p` is from its middle line. All in a square from 0 to 1.
fn sign(look: Look, p: P) -> f32 {
    match look {
        Look::Safe => lines(p, &[(0.28, 0.52), (0.44, 0.68), (0.73, 0.35)]),
        Look::Busy => lines(p, &[(0.27, 0.38), (0.72, 0.38), (0.58, 0.25)]).min(lines(p, &[(0.73, 0.62), (0.28, 0.62), (0.42, 0.75)])),
        Look::Ask => lines(p, &[(0.5, 0.24), (0.5, 0.56)]).min(lines(p, &[(0.5, 0.75), (0.5, 0.751)])),
        Look::Wrong => lines(p, &[(0.34, 0.34), (0.66, 0.66)]).min(lines(p, &[(0.66, 0.34), (0.34, 0.66)])),
        Look::Away => lines(p, &[(0.28, 0.5), (0.72, 0.5)]),
        Look::Stopped => lines(p, &[(0.4, 0.33), (0.4, 0.67)]).min(lines(p, &[(0.6, 0.33), (0.6, 0.67)])),
    }
}
/// `size` times `size` points of red, green, blue and how opaque they are, from the top left.
pub fn draw(look: Look, size: u32) -> Vec<u8> {
    let (n, sub) = (size as f32, 4);
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (mut inside, mut white) = (0, 0);
            for i in 0..sub * sub {
                let at = |v: u32, i: u32| (v as f32 + (i as f32 + 0.5) / sub as f32) / n;
                let p = (at(x, i % sub), at(y, i / sub));
                if (p.0 - 0.5).hypot(p.1 - 0.5) < 0.49 {
                    inside += 1;
                    white += (sign(look, p) < 0.065) as u32
                }
            }
            let mix = |c: u8| if inside == 0 { 0 } else { ((c as u32 * (inside - white) + 255 * white) / inside) as u8 };
            out.extend(colour(look).map(mix));
            out.push((inside * 255 / (sub * sub)) as u8)
        }
    }
    out
}
