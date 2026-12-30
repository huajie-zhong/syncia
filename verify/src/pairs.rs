//! Every earlier state of both laptops stays available: each step starts from ANY pair of them, and at the end EVERY pair
//! synchronizes. Old backups are the cheapest way to put two states together that nobody thought of. (After
//! `search_no_limits.py`, which does the same with the rules alone.)
use crate::{events::{Event, Event::*}, guide, hunt, sim::*};
use std::time::{Duration, Instant};

/// Mostly a recent one: a story is made of steps that build on each other.
fn pick(r: &mut hunt::Rng, n: usize) -> usize { if r.below(3) == 0 { r.below(n) } else { let mut back = 0; while back + 1 < n && r.below(2) == 0 { back += 1 } n - 1 - back } }

/// One run: the steps, and what went wrong if anything did.
pub fn one(bug: &'static str, r: &mut hunt::Rng, longest: usize, tries: &mut u64) -> Option<Vec<Event>> {
    let (allowed, paths, calm) = guide::kinds(r); let mut w = World::new(bug); w.remember(); let mut e = vec![];
    let go = |w: &mut World, x: Event, e: &mut Vec<Event>| { e.push(x); w.apply(x); w.remember(); w.wrong.is_some() };
    for _ in 0..2 + r.below(longest - 1) {
        if r.below(3) == 0 { for l in 0..2 { if r.below(2) == 0 { let n = pick(r, w.images(l)); if go(&mut w, Restore(l, n), &mut e) { return Some(e) } } } }
        let x = guide::aimed(r, &w, &allowed, paths, calm); if go(&mut w, x, &mut e) { return Some(e) }
    }
    for i in 0..w.images(0) { for j in 0..w.images(1) { *tries += 1; let mut v = w.clone(); let more = [Restore(0, i), Restore(1, j), Sync([None; 2])]; for x in more { v.apply(x) } if v.wrong.is_some() { e.extend(more); return Some(e) } } }
    None
}
/// Until something is found or the time is over. Returns runs, pairs, and what was found, made small.
pub fn search(bug: &'static str, seed: u64, longest: usize, end: Duration, stop: &std::sync::atomic::AtomicBool) -> (u64, u64, Option<(Vec<Event>, String)>) {
    use std::sync::atomic::Ordering::Relaxed; let t = Instant::now(); let (mut n, mut tries) = (0, 0);
    while t.elapsed() < end && !stop.load(Relaxed) { n += 1; if let Some(e) = one(bug, &mut hunt::Rng::new(seed.wrapping_add(n)), longest, &mut tries) {
        let why = crate::events::run(bug, &e).expect("the same again"); if !bug.is_empty() && crate::events::run("", &e).is_some() { continue } stop.store(true, Relaxed); return (n, tries, Some(hunt::small(bug, &e, &why))) } }
    (n, tries, None)
}
