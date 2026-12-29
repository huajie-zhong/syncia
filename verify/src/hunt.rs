//! Random runs and making a counterexample small. Same seed, same runs.
use crate::{events::{Event, Event::*}, sim::*};
pub struct Rng(u64);
impl Rng { pub fn new(s: u64) -> Self { Rng(s.wrapping_mul(0x9E3779B97F4A7C15) | 1) } pub fn below(&mut self, n: usize) -> usize { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; ((self.0.wrapping_mul(0x2545F4914F6CDD1D) >> 33) as usize) % n } }
/// Each run uses only some kinds of events ("swarm"): many bugs need the absence of the others.
pub fn random(r: &mut Rng, longest: usize) -> Vec<Event> {
    let allowed: Vec<usize> = match r.below(4) { 0 | 1 => (0..1 + r.below(2)).map(|_| 2 + r.below(8)).collect(), 2 => (2..10).filter(|_| r.below(2) == 0).collect(), _ => (2..10).collect() }; let paths = 1 + r.below(PATHS); let calm = r.below(3) == 0;
    (0..1 + r.below(longest)).map(|_| {
        let act = |r: &mut Rng| [Act::New, Act::New, Act::Delete, Act::First][r.below(4)];
        let kind = if allowed.is_empty() || r.below(2) == 0 { r.below(2) } else { allowed[r.below(allowed.len())] };
        let fault = |r: &mut Rng, kind: usize| (r.below(45) as u32, match kind { 2 => Fault::Cut, 3 | 4 => Fault::Power { l: r.below(2), files: r.below(4) as u8, db: r.below(4) as u8, torn: r.below(3) == 0 }, _ => Fault::Save { l: r.below(2), p: r.below(paths), act: act(r) } });
        match kind {
            0 => Save(r.below(2), r.below(paths), if calm { Act::New } else { act(r) }), 1 => Sync([None; 2]),
            2..=5 => { let a = fault(r, kind); let b = if r.below(3) == 0 { let k = allowed[r.below(allowed.len())].min(5); Some(fault(r, k)) } else { None }; Sync([Some(a), b]) }
            6 => Restore(r.below(2), r.below(8)), 7 => if r.below(2) == 0 { LoseDb(r.below(2)) } else { Prune(r.below(2)) }, 8 => Choose(r.below(paths), r.below(2)), _ => Power(r.below(2), r.below(4) as u8, r.below(4) as u8, r.below(3) == 0),
        }
    }).collect()
}
/// Leaves out events and faults and lowers numbers as long as something still goes wrong in the same way.
pub fn shrink(mut e: Vec<Event>, fails: &mut dyn FnMut(&[Event]) -> bool) -> Vec<Event> {
    loop { let mut better = false;
        for n in [4, 2, 1] { let mut i = 0; while i < e.len() { let mut t = e.clone(); t.drain(i..(i + n).min(e.len())); if fails(&t) { e = t; better = true } else { i += 1 } } }
        for i in 0..e.len() { for s in simpler(e[i]) { let mut t = e.clone(); t[i] = s; if fails(&t) { e = t; better = true; break } } }
        if !better { return e } }
}
fn simpler(e: Event) -> Vec<Event> {
    fn fault((k, f): (u32, Fault)) -> Vec<(u32, Fault)> { let mut v: Vec<_> = (0..k).map(|j| (j, f)).collect(); match f { Fault::Power { l, files, db, torn } => { if torn { v.push((k, Fault::Power { l, files, db, torn: false })) } if files != 1 { v.push((k, Fault::Power { l, files: 1, db, torn })) } if db != 1 { v.push((k, Fault::Power { l, files, db: 1, torn })) } } Fault::Save { l, p, act } if act != Act::New => v.push((k, Fault::Save { l, p, act: Act::New })), _ => {} } v }
    match e {
        Sync([Some(a), b]) => { let mut v = vec![Sync([b, None])]; if b.is_some() { v.push(Sync([Some(a), None])) } v.extend(fault(a).into_iter().map(|x| Sync([Some(x), b]))); if let Some(b) = b { v.extend(fault(b).into_iter().map(|x| Sync([Some(a), Some(x)]))) } v }
        Restore(l, n) => (0..n).map(|m| Restore(l, m)).collect(), Save(l, p, a) if a != Act::New => vec![Save(l, p, Act::New)], Power(l, f, d, true) => vec![Power(l, f, d, false)], _ => vec![],
    }
}
/// What kind of failure it is: the message without laptops, paths and versions.
pub fn kind(why: &str) -> String { let mut out = String::new(); for c in why.chars() { if c.is_ascii_digit() { if !out.ends_with('#') { out.push('#') } } else { out.push(c) } } out }
/// Made small without turning into a different failure.
pub fn small(bug: &'static str, e: &[Event], why: &str) -> (Vec<Event>, String) { let k = kind(why); let s = shrink(e.to_vec(), &mut |t| crate::events::run(bug, t).is_some_and(|w| kind(&w) == k) && (bug.is_empty() || crate::events::run("", t).is_none())); let why = crate::events::run(bug, &s).unwrap(); (s, why) }
/// The first failing run of a seed, made small. Returns the number of runs, the first finding and the small one.
pub fn hunt(bug: &'static str, seed: u64, runs: u64, longest: usize, stop: &std::sync::atomic::AtomicBool) -> (u64, Option<(Vec<Event>, Vec<Event>, String)>) {
    for n in 0..runs { if stop.load(std::sync::atomic::Ordering::Relaxed) { return (n, None) } let e = random(&mut Rng::new(seed.wrapping_add(n).wrapping_add(1)), longest); if let Some(why) = crate::events::run(bug, &e) { stop.store(true, std::sync::atomic::Ordering::Relaxed); let (small, why) = small(bug, &e, &why); return (n + 1, Some((e, small, why))) } }
    (runs, None)
}
