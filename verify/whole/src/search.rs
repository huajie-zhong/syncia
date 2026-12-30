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
    // Seldom, because they do not fit into every system.
    match d.roll(30) {
        0 => return Point { l, p },
        1 => return Runnable { l, p },
        2 => return Foreign { l, p },
        3 => return Save { l, p: d.one(&["A", "D/b"]), how: d.one(&[How::Over, How::New]) },
        4 => return { let (p, to) = d.one(&[("a", "A"), ("d", "D")]); Move { l, p, to } },
        _ => {}
    }
    match d.roll(17) {
        0..=6 => Save { l, p, how: d.one(&[How::Over, How::New, How::Large, How::Dated]) },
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
    match d.roll(20) {
        18 if d.roll(5) == 0 => Wipe { l },
        18 => if d.roll(3) == 0 { Front { l } } else { Aside { l, p: d.one(DIRS) } },
        0 => Shut { l, p: d.one(FILES) },
        1 => Shut { l, p: d.one(DIRS) },
        2 => Free { l, p: d.one(&[FILES, DIRS].concat()) },
        3 => Full { l }, 4 => Room { l },
        5 => Fail { l },
        6..=7 => Kill { l }, 8 => Restart { l },
        9..=10 => Power { l, names: d.roll(9) as u8, blocks: d.roll(9) as u8 },
        11 => d.one(&[Cut, Hush, Slow, Mute, Wall { l }, Address { l }]), 12 => Link,
        13 => Overflow { l },
        14 => if d.roll(2) == 0 { Late { l } } else { Tell { l } },
        15 => if d.roll(2) == 0 { Gone { l } } else { Empty { l } },
        17 => Clock { l, seconds: d.one(&[-28_800, -3, 3, 28_800]) },
        16 => if d.roll(3) == 0 { Pause { seconds: 70 } } else { Sleep { l, seconds: d.one(&[3, 20, 100, 4000]) } },
        _ => Back { l },
    }
}
fn when(d: &mut Dice) -> u32 { match d.roll(10) { 0..=3 => u32::MAX, 4 => 0, 5..=6 => d.roll(20) as u32, _ => d.roll(400) as u32 } }
pub fn random(seed: u64) -> Case {
    let mut d = Dice(seed);
    let windows = d.one(&[[false, false], [true, true]]);
    let n = 2 + d.roll(12);
    let bad = d.roll(4);
    let (mut steps, mut last) = (vec![], None);
    for _ in 0..n { let op = if d.roll(10) < bad * 2 { trouble(&mut d) } else { edit(&mut d, last) }; if let Save { l, p, .. } | Delete { l, p } | Open { l, p, .. } = op { last = Some((l, p)) } steps.push((when(&mut d), op)) }
    Case { windows, steps, seed: d.roll(1 << 20) }
}
/// Small stories, with nothing that goes wrong.
fn stories() -> Vec<Vec<(u32, Op)>> {
    const Q: u32 = u32::MAX;
    let save = |l, p, how| (Q, Save { l, p, how });
    let list = |l, what| (Q, List { l, what });
    vec![
        vec![],
        vec![save(0, "a", How::New), save(1, "a", How::Over), (Q, Delete { l: 0, p: "a" })],
        vec![save(1, "d/b", How::Large), save(0, "d/b", How::Large)],
        vec![save(0, "a", How::New), (0, Save { l: 1, p: "a", how: How::New }), save(1, "b", How::New)],
        vec![save(0, "d/b", How::Over), save(1, "d/c", How::New), (Q, Move { l: 0, p: "d", to: "h" }), (Q, DeleteDir { l: 1, p: "h" })],
        vec![save(1, "b", How::New), (Q, Restart { l: 0 }), save(0, "b", How::Over), (Q, Restart { l: 1 }), save(1, "b", How::Over)],
        vec![(Q, Cut), save(0, "a", How::New), save(1, "a", How::Over), save(0, "b", How::New), (Q, Link), (Q, Delete { l: 1, p: "b" })],
        vec![save(0, "b", How::New), list(1, "b"), save(0, "b", How::Over), list(0, "")],
        vec![save(0, "a", How::Over), (Q, Open { l: 1, p: "a", kind: false }), save(0, "a", How::New), (Q, Close { l: 1 })],
    ]
}
/// These calls change nothing.
const READS: &[&str] = &["boot", "canonicalize", "clone", "exists", "info", "list", "lock", "metadata", "name", "open", "read", "stat", "watch"];
/// Every story on every pair of systems, and before every call: the program ends (if the call changes something, as
/// otherwise the disk is the same as after the one before), the power fails and leaves this or that, or the call fails.
/// `others`: not a fault then, but a person or program does something on either laptop with the file or folder that the
/// story is about, or the network goes.
pub fn every(others: bool) -> Vec<Case> {
    let mut out = vec![];
    for steps in stories() { for windows in [[false, false], [true, true]] {
        let case = Case { windows, steps: steps.clone(), seed: 0 };
        out.push(case.clone());
        let (p, dir) = steps.iter().rev().find_map(|s| match s.1 { Save { p, .. } | Delete { p, .. } | Open { p, .. } => Some(p), _ => None }).map_or(("a", "d"), |p| (p, if p.contains('/') { "d" } else { p }));
        let Ok(o) = run(&case, false) else { continue };
        let changes: Vec<bool> = o.log.iter().map(|c| !READS.contains(&c.1)).collect();
        for (at, &(l, _)) in o.log.iter().enumerate() {
            // The last step that came before this call.
            let i = o.steps.iter().rposition(|&s| s <= at).map_or(0, |i| i + 1);
            let after = (at - i.checked_sub(1).map_or(0, |i| o.steps[i])) as u32;
            let mut two = |op, then: Option<Op>| {
                let mut c = case.clone();
                if let Some(next) = c.steps.get_mut(i).filter(|s| s.0 != u32::MAX) { next.0 = next.0.saturating_sub(after) }
                c.steps.splice(i..i, [(after, op)].into_iter().chain(then.map(|op| (u32::MAX, op))));
                out.push(c)
            };
            let mut add = |op| two(op, None);
            if others {
                // Before calls that only read, the same as before the next one that changes something, but for the reader itself.
                for l in 0..2 { for op in [Save { l, p, how: How::Over }, Save { l, p, how: How::New }, Delete { l, p }, Move { l, p, to: "c" }, Open { l, p, kind: false }, Shut { l, p: dir }] { add(op) } }
                if p.contains('/') { for l in 0..2 { add(Aside { l, p: dir }) } }
                add(Wipe { l });
                for op in [Cut, Hush, Sleep { l, seconds: 100 }, Clock { l, seconds: -28_800 }, Clock { l, seconds: 28_800 }] { add(op) }
                continue
            }
            add(Fail { l });
            if changes[at] {
                add(Kill { l });
                for names in [0, 4, 8] { for blocks in [0, 8] { add(Power { l, names, blocks }) } }
                // The next run does not know what this one wrote, and says that all is done. Then the power fails.
                two(Restart { l }, Some(Power { l, names: 8, blocks: 0 }));
                for op in [Fail { l }, Kill { l }] { for (names, blocks) in [(8, 0), (0, 8)] { two(op.clone(), Some(Power { l, names, blocks })) } }
            }
        }
    } }
    out
}
/// One of the cases of `every`, and a second fault soon after the first: in the repair, most of the time.
pub fn twice(all: &[Case], seed: u64) -> Case {
    let mut d = Dice(seed);
    loop {
        let mut case = d.one(all);
        let Some(i) = case.steps.iter().position(|s| matches!(s.1, Fail { .. } | Kill { .. } | Power { .. })) else { continue };
        let Ok(o) = run(&case, false) else { return case };
        let Some(&from) = o.steps.get(i) else { continue };
        let calls: Vec<usize> = (from..o.log.len()).filter(|&at| !READS.contains(&o.log[at].1)).take(150).collect();
        if calls.is_empty() { continue }
        let at = d.one(&calls);
        let l = o.log[at].0;
        let j = o.steps.iter().rposition(|&s| s <= at).map_or(0, |j| j + 1);
        let after = (at - o.steps[j - 1]) as u32;
        if let Some(next) = case.steps.get_mut(j).filter(|s| s.0 != u32::MAX) { next.0 = next.0.saturating_sub(after) }
        let op = match d.roll(5) { 0 => Fail { l }, 1 => Kill { l }, _ => Power { l, names: d.one(&[0, 4, 8]), blocks: d.one(&[0, 4, 8]) } };
        case.steps.insert(j, (after, op));
        return case
    }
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
