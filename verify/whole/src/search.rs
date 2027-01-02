//! Finds cases that go wrong, and makes them small.
use crate::{git::Do, world::{play, run, Case, How, Name, Op, Op::*, Outcome, CUTS, READS}};
use std::{collections::{hash_map::Entry, BTreeMap, HashMap}, sync::{atomic::{AtomicU64, Ordering}, Mutex}, time::{Duration, Instant}};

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
    // Old versions are only deleted on a later day.
    if d.roll(8) == 0 { let at = d.roll(steps.len() as u64 + 1) as usize; let l = d.roll(2) as usize; steps.splice(at..at, [(u32::MAX, Pause { seconds: 90_000 }), (when(&mut d), DeleteOld { l })]); }
    Case { windows, steps, seed: d.roll(1 << 20), trial: false }
}
/// What a person does with a repository.
fn repo_edit(d: &mut Dice) -> Op {
    let (l, p) = (d.roll(2) as usize, d.one(&["r/a", "r/b", "r/d/c"]));
    let what = match d.roll(24) {
        0..=5 => return Save { l, p, how: d.one(&[How::Over, How::New, How::Large, How::Dated]) },
        6 => return Delete { l, p },
        7 => return if d.roll(3) == 0 { let (p, to) = d.one(&[("r", "s"), ("s", "r"), ("r/a", "r/b"), ("r/d", "r/e")]); Move { l, p, to } } else { Open { l, p, kind: d.roll(2) == 0 } },
        8 => return if d.roll(4) == 0 { DeleteDir { l, p: "r" } } else { Close { l } },
        9..=10 => Do::Add(d.one(&["a", "b", "d/c"])),
        11..=14 => Do::Commit { all: true },
        15 => Do::Commit { all: false },
        16..=18 => Do::Switch(d.one(&["main", "x"])),
        19..=20 => Do::Merge,
        21 => Do::Drop(d.one(&["main", "x"])),
        22 => Do::Back,
        _ => Do::Pack,
    };
    Git { l, what, slow: d.roll(2) == 0 }
}
/// The same with a worktree.
pub fn trees(seed: u64) -> Case {
    let mut case = repos(!seed);
    let mut d = Dice(seed);
    let l = d.roll(2) as usize;
    let tree = |d: &mut Dice, l| Git { l, what: Do::Tree(d.one(&["w", "x", "main"])), slow: d.roll(3) == 0 };
    for (_, op) in &mut case.steps[3..] {
        let to = match d.roll(8) { 0 => { let l = d.roll(2) as usize; Some(tree(&mut d, l)) } 1 => Some(Git { l: d.roll(2) as usize, what: Do::Leave, slow: d.roll(3) == 0 }), 2..=4 => None, _ => match op {
            Save { p, .. } | Delete { p, .. } | Open { p, .. } => { *p = match *p { "r/a" => "w/a", "r/b" => "w/b", "r/d/c" => "w/d/c", p => p }; None }
            DeleteDir { p, .. } if *p == "r" => { *p = "w"; None }
            Git { l, what, slow } if !matches!(what, Do::Drop(_) | Do::Pack) => Some(Git { l: *l, what: Do::In(Box::new(what.clone())), slow: *slow }),
            _ => None,
        } };
        if let Some(to) = to { *op = to }
    }
    let at = if d.roll(4) == 0 { 3 + d.roll(case.steps.len() as u64 - 2) as usize } else { 3 };
    let first = tree(&mut d, l);
    case.steps.insert(at, (if d.roll(3) == 0 { d.roll(1500) as u32 } else { u32::MAX }, first));
    case
}
pub fn repos(seed: u64) -> Case {
    let mut d = Dice(seed);
    let windows = d.one(&[[false, false], [true, true]]);
    let l = d.roll(2) as usize;
    let mut steps = vec![(u32::MAX, Save { l, p: "r/a", how: How::New }), (u32::MAX, Git { l, what: Do::Init, slow: false }), (u32::MAX, Git { l, what: Do::Commit { all: true }, slow: false })];
    if d.roll(2) == 0 {
        // Something small, and while it is on its way one or two things more, at any call.
        for _ in 0..d.roll(3) { steps.push((u32::MAX, repo_edit(&mut d))) }
        for _ in 0..1 + d.roll(2) { let op = if d.roll(3) == 0 { trouble(&mut d) } else { repo_edit(&mut d) }; steps.push((d.roll(1500) as u32, op)) }
        return Case { windows, steps, seed: d.roll(1 << 20), trial: false }
    }
    let bad = d.roll(4);
    for _ in 0..2 + d.roll(12) { let op = if d.roll(10) < bad { trouble(&mut d) } else if d.roll(12) == 0 { match edit(&mut d, None) { List { l, .. } => List { l, what: d.one(&["/d", "/r/d", "b"]) }, op => op } } else { repo_edit(&mut d) }; steps.push((when(&mut d), op)) }
    Case { windows, steps, seed: d.roll(1 << 20), trial: false }
}
/// The same with a trial. Most things happen in the real folder.
pub fn trial(seed: u64) -> Case {
    let mut case = random(seed);
    let mut d = Dice(!seed);
    for (_, op) in &mut case.steps { if let Save { l, .. } | List { l, .. } | Delete { l, .. } | Move { l, .. } | DeleteDir { l, .. } | Point { l, .. } | Runnable { l, .. } | Foreign { l, .. } = op { if d.roll(5) > 0 { *l = 0 } } }
    Case { trial: true, ..case }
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
        // A folder becomes a file, and that one a folder again.
        vec![save(0, "e/f/g", How::New), (Q, DeleteDir { l: 1, p: "e/f" }), (0, Save { l: 1, p: "e/f", how: How::New }), (Q, Delete { l: 0, p: "e/f" }), (0, Save { l: 0, p: "e/f/g", how: How::New })],
    ]
}
/// The same with a repository, and the last ones with a worktree.
pub fn repo_stories() -> Vec<Vec<(u32, Op)>> {
    const Q: u32 = u32::MAX;
    let save = |l, p, how| (Q, Save { l, p, how });
    let git = |l, what| (Q, Git { l, what, slow: false });
    let all = || Do::Commit { all: true };
    let inside = |what| Do::In(Box::new(what));
    let after = |more: Vec<(u32, Op)>| [vec![save(0, "r/a", How::New), git(0, Do::Init), git(0, all())], more].concat();
    vec![
        after(vec![]),
        // A commit, and something that is not in one yet.
        after(vec![save(1, "r/a", How::Over), git(1, all()), save(0, "r/b", How::New), git(0, Do::Add("b")), save(0, "r/b", How::Over)]),
        // Another branch is opened, and goes on here, and then there.
        after(vec![git(0, Do::Switch("x")), save(0, "r/d/c", How::New), git(0, all()), git(1, Do::Switch("main")), (Q, Delete { l: 1, p: "r/a" })]),
        // Both commit without the other one, and one of them merges.
        after(vec![(Q, Cut), save(0, "r/a", How::Over), git(0, all()), save(1, "r/b", How::New), git(1, all()), (Q, Link), git(1, Do::Merge)]),
        after(vec![git(0, Do::Switch("x")), git(0, Do::Switch("main")), git(0, Do::Pack), git(1, Do::Drop("x")), git(1, Do::Back)]),
        after(vec![(Q, DeleteDir { l: 1, p: "r" }), save(0, "r/a", How::New), git(0, Do::Init), git(0, all())]),
        after(vec![git(0, Do::Tree("w")), save(1, "w/a", How::Over), git(1, inside(all())), git(0, Do::Leave)]),
        after(vec![git(1, Do::Tree("w")), (Q, Cut), save(0, "w/a", How::Over), git(0, inside(all())), save(1, "w/b", How::New), git(1, inside(all())), (Q, Link)]),
    ]
}
/// Every story on every pair of systems, and before every call: the program ends (if the call changes something, as
/// otherwise the disk is the same as after the one before), the power fails and leaves this or that, or the call fails.
/// `others`: not a fault then, but a person or program does something on either laptop with the file or folder that the
/// story is about, or the network goes. A case that cannot differ from one before it is left out:
/// what a person does on a laptop only matters again once Syncia looked at the folder there, or took another step; a
/// power cut only if the disk after it is another one; the end of the program only if the disk is. The second list has what
/// was left out, each with the number of the case that stands for it: `alike` compares them.
pub fn every(others: bool, seed: u64) -> (Vec<Case>, Vec<(usize, Case)>) { every_of(stories(), others, seed) }
pub fn every_of(stories: Vec<Vec<(u32, Op)>>, others: bool, seed: u64) -> (Vec<Case>, Vec<(usize, Case)>) {
    let (mut out, mut left) = (vec![], vec![]);
    for steps in stories { for windows in [[false, false], [true, true]] {
        let case = Case { windows, steps: steps.clone(), seed, trial: false };
        out.push(case.clone());
        let (p, dir) = steps.iter().rev().find_map(|s| match s.1 { Save { p, .. } | Delete { p, .. } | Open { p, .. } => Some(p), _ => None }).map_or(("a", "d"), |p| (p, if p.contains('/') { "d" } else { p }));
        let Ok(o) = play(&case, false, true) else { continue };
        let mut seen = HashMap::new();
        let changes: Vec<bool> = o.log.iter().map(|c| !READS.contains(&c.1)).collect();
        for (at, &(l, _)) in o.log.iter().enumerate() {
            // The last step that came before this call.
            let i = o.steps.iter().rposition(|&s| s <= at).map_or(0, |i| i + 1);
            let after = (at + 1 - i.checked_sub(1).map_or(0, |i| o.steps[i])) as u32;
            let (mark, cuts) = o.marks[at];
            // `key`: what else it depends on.
            let mut add = |key: [u64; 4], op: Op, then: Option<Op>| {
                let mut c = case.clone();
                if let Some(next) = c.steps.get_mut(i).filter(|s| s.0 != u32::MAX) { next.0 = next.0.saturating_sub(after) }
                let what = match (&op, &then) { (Power { .. }, None) => String::new(), _ => format!("{op:?} {then:?}") };
                let key = (mark.turn, l, key, what);
                c.steps.splice(i..i, [(after, op)].into_iter().chain(then.map(|op| (u32::MAX, op))));
                match seen.entry(key) { Entry::Occupied(e) => left.push((*e.get(), c)), Entry::Vacant(e) => { e.insert(out.len()); out.push(c) } }
            };
            let (at64, disk) = (at as u64, [mark.disk, mark.seen]);
            if others {
                for l in 0..2 {
                    let key = [mark.folder[l].0, mark.folder[l].1, 0, 0];
                    for op in [Save { l, p, how: How::Over }, Save { l, p, how: How::New }, Delete { l, p }, Move { l, p, to: "c" }, Open { l, p, kind: false }, Shut { l, p: dir }] { add(key, op, None) }
                    if p.contains('/') { add(key, Aside { l, p: dir }, None) }
                }
                add([at64, 0, 0, 0], Wipe { l }, None);
                for op in [Cut, Hush, Sleep { l, seconds: 100 }] { add([0; 4], op, None) }
                for seconds in [-28_800, 28_800] { add([mark.folder[l].0, mark.disk, mark.asked[l], 0], Clock { l, seconds }, None) }
                continue
            }
            add([at64, 0, 0, 0], Fail { l }, None);
            if changes[at] {
                // After the last call of a step the program still sends what it has to say.
                let ends = o.marks.get(at + 1).is_none_or(|m| m.0.turn != mark.turn) as u64;
                add([disk[0], disk[1], 0, ends], Kill { l }, None);
                for (i, (names, blocks)) in CUTS.into_iter().enumerate() {
                    // The first of these six that leaves this disk.
                    let i = cuts[..i].iter().position(|c| *c == cuts[i]).unwrap_or(i);
                    if CUTS[i] == (names, blocks) { add([cuts[i], mark.seen, 0, ends], Power { l, names, blocks }, None) }
                }
                // The next run does not know what this one wrote, and says that all is done. Then the power fails.
                add([disk[0], disk[1], cuts[4], cuts[6] ^ ends], Restart { l }, Some(Power { l, names: 8, blocks: 0 }));
                for (names, blocks, i) in [(8, 0, 4), (0, 8, 1)] {
                    // The next run may make the disk write its cache, and does not know what was not even there.
                    add([at64, 0, 0, 0], Fail { l }, Some(Power { l, names, blocks }));
                    add([disk[0], disk[1], cuts[i], cuts[if i == 4 { 6 } else { 7 }] ^ ends], Kill { l }, Some(Power { l, names, blocks }))
                }
            }
        }
    } }
    (out, left)
}
/// Whether a case that was left out goes exactly as the one that stands for it: the same end, and the same calls of each
/// laptop, all or, if the program ended there, from then on. Only for `seed` 1, whose clock never says the same
/// twice, as otherwise a few µs decide in which tick of the clock something falls.
pub fn alike(a: &Case, b: &Case) -> Result<(), String> {
    let i = (0..a.steps.len()).find(|&i| a.steps[i] != b.steps[i]).unwrap();
    match [a, b].map(|c| run(c, false)) {
        [Err(a), Err(b)] if kind(&a) == kind(&b) => Ok(()),
        [Ok(a), Ok(b)] => {
            for l in 0..2 {
                // Only what changes something, and without the order: threads take turns in another way, and reads may come after the end.
                let calls = |o: &Outcome, from: usize| { let mut c = BTreeMap::new(); for x in o.log[from..].iter().filter(|c| c.0 == l && !READS.contains(&c.1)) { *c.entry(x.1).or_insert(0) += 1 } c };
                if calls(&a, 0) != calls(&b, 0) && calls(&a, a.steps[i]) != calls(&b, b.steps[i]) { return Err(format!("laptop {l}: {:?} and {:?}", calls(&a, 0), calls(&b, 0))) }
            }
            Ok(())
        }
        [a, b] => Err(format!("{:?} and {:?}", a.err(), b.err())),
    }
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
        let after = (at + 1 - o.steps[j - 1]) as u32;
        if let Some(next) = case.steps.get_mut(j).filter(|s| s.0 != u32::MAX) { next.0 = next.0.saturating_sub(after) }
        let op = match d.roll(5) { 0 => Fail { l }, 1 => Kill { l }, _ => Power { l, names: d.one(&[0, 4, 8]), blocks: d.one(&[0, 4, 8]) } };
        case.steps.insert(j, (after, op));
        return case
    }
}
/// The kind of a mistake.
pub fn kind(e: &str) -> &str { e.split([':', ' ']).next().unwrap() }
/// A case that takes a minute of real time hangs without a single call, so nothing in the simulator can stop it. Otherwise the whole search would wait for ever.
static RUNNING: Mutex<BTreeMap<u64, (Instant, Case)>> = Mutex::new(BTreeMap::new());
pub fn watch() {
    std::thread::spawn(|| loop {
        std::thread::sleep(Duration::from_secs(5));
        if let Some((_, case)) = RUNNING.lock().unwrap().values().find(|r| r.0.elapsed().as_secs() > 60) { println!("STUCK for a minute: {}", ron::to_string(case).unwrap()); std::process::exit(1) }
    });
}
pub fn attempt(case: &Case) -> Result<(), String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    RUNNING.lock().unwrap().insert(id, (Instant::now(), case.clone()));
    let out = std::panic::catch_unwind(|| run(case, false)).unwrap_or_else(|e| Err(format!("PANIC: {}", e.downcast_ref::<String>().cloned().or(e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default()))).map(drop);
    RUNNING.lock().unwrap().remove(&id);
    out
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
