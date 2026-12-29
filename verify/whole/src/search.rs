//! Finds cases that go wrong, and makes them small.
use crate::world::{run, Case, How, Name, Op, Op::*};

pub struct Dice(pub u64);
impl Dice {
    pub fn roll(&mut self, n: u64) -> u64 { self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15); let mut z = self.0; z = (z ^ z >> 30).wrapping_mul(0xBF58_476D_1CE4_E5B9); z = (z ^ z >> 27).wrapping_mul(0x94D0_49BB_1331_11EB); (z ^ z >> 31) % n }
    fn one<T: Clone>(&mut self, all: &[T]) -> T { all[self.roll(all.len() as u64) as usize].clone() }
}
const FILES: &[Name] = &["a", "b", "d/b", "d/c", "e/f/g"];
const DIRS: &[Name] = &["d", "e", "e/f", "h"];

/// What people and programs do.
pub fn edit(d: &mut Dice, last: Option<(usize, Name)>) -> Op {
    // Often the same file again: most mistakes need two things that happen to one file.
    let (l, p) = (d.roll(2) as usize, d.one(FILES));
    let (l, p) = match last { Some(x) if d.roll(3) == 0 => x, Some(x) if d.roll(3) == 0 => (l, x.1), _ => (l, p) };
    match d.roll(17) {
        0..=6 => Save { l, p, how: d.one(&[How::Over, How::New, How::Large]) },
        7..=8 => Delete { l, p },
        9 => Move { l, p, to: d.one(FILES) },
        10..=11 => Move { l, p: d.one(DIRS), to: d.one(DIRS) },
        12 => DeleteDir { l, p: d.one(DIRS) },
        13..=14 => Open { l, p, kind: d.roll(2) == 0 },
        15 => List { l, what: d.one(&["", "/d", "b", "/e/f"]) },
        _ => Close { l },
    }
}
/// What goes wrong.
pub fn trouble(d: &mut Dice) -> Op {
    let l = d.roll(2) as usize;
    match d.roll(17) {
        0 => Shut { l, p: d.one(FILES) },
        1 => Shut { l, p: d.one(DIRS) },
        2 => Free { l, p: d.one(&[FILES, DIRS].concat()) },
        3 => Full { l }, 4 => Room { l },
        5 => Fail { l },
        6..=7 => Kill { l }, 8 => Restart { l },
        9..=10 => Power { l, names: d.roll(9) as u8, blocks: d.roll(9) as u8 },
        11 => Cut, 12 => Link,
        13 => Overflow { l },
        14 => if d.roll(2) == 0 { Late { l } } else { Tell { l } },
        15 => if d.roll(2) == 0 { Gone { l } } else { Empty { l } },
        _ => Back { l },
    }
}
fn when(d: &mut Dice) -> u32 { match d.roll(10) { 0..=3 => u32::MAX, 4 => 0, 5..=6 => d.roll(20) as u32, _ => d.roll(400) as u32 } }
pub fn random(seed: u64) -> Case {
    let mut d = Dice(seed);
    let windows = d.one(&[[false, false], [true, true], [false, true], [true, false]]);
    let n = 2 + d.roll(12);
    let bad = d.roll(4);
    let (mut steps, mut last) = (vec![], None);
    for _ in 0..n { let op = if d.roll(10) < bad * 2 { trouble(&mut d) } else { edit(&mut d, last) }; if let Save { l, p, .. } | Delete { l, p } | Open { l, p, .. } = op { last = Some((l, p)) } steps.push((when(&mut d), op)) }
    Case { windows, steps, seed: d.roll(1 << 20) }
}
/// The kind of a mistake.
pub fn kind(e: &str) -> &str { e.split([':', ' ']).next().unwrap() }
pub fn attempt(case: &Case) -> Result<(), String> {
    std::panic::catch_unwind(|| run(case, false)).unwrap_or_else(|e| Err(format!("PANIC: {}", e.downcast_ref::<String>().cloned().or(e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default()))).map(drop)
}
pub fn small(mut case: Case, error: &str) -> (Case, String) {
    let mut error = error.to_string();
    let try_it = |c: &Case, case: &mut Case, error: &mut String| match attempt(c) { Err(e) if kind(&e) == kind(error) => { *case = c.clone(); *error = e; true } _ => false };
    loop {
        let mut better = false;
        let mut i = 0;
        while i < case.steps.len() { let mut c = case.clone(); c.steps.remove(i); if try_it(&c, &mut case, &mut error) { better = true } else { i += 1 } }
        for i in 0..case.steps.len() {
            let n = case.steps[i].0;
            for m in [u32::MAX, 0, n / 2, n.saturating_sub(1)] { if (m == u32::MAX && n != m) || (m < n && n != u32::MAX) { let mut c = case.clone(); c.steps[i].0 = m; if try_it(&c, &mut case, &mut error) { better = true; break } } }
        }
        if case.seed > 1 { for s in [0, 1] { let mut c = case.clone(); c.seed = s; if try_it(&c, &mut case, &mut error) { better = true; break } } }
        if !better { return (case, error) }
    }
}
