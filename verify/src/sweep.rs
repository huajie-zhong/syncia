//! One fault of every kind at every step of a synchronization, in each of a few situations. Complete, and done in a few seconds.
use crate::{events::{run, Event, Event::*}, sim::*};
/// Laptop l has something to send, or both have. The files are small numbers of ordinary acts away from the start.
fn situations() -> Vec<Vec<Event>> {
    let quiet = Sync([None; 2]); let mut v = vec![];
    for l in 0..2 { let o = 1 - l;
        v.push(vec![Save(l, 0, Act::New)]); v.push(vec![Save(l, 0, Act::Delete)]); v.push(vec![Save(l, 1, Act::New)]);
        v.push(vec![Save(l, 0, Act::New), quiet, Save(l, 0, Act::First)]); v.push(vec![Save(l, 0, Act::New), quiet, Save(o, 0, Act::Delete)]); v.push(vec![Save(l, 0, Act::New), Save(o, 1, Act::New)]);
        v.push(vec![Save(l, 0, Act::New), Save(l, 1, Act::New)]); v.push(vec![Save(l, 0, Act::Delete), Save(l, 1, Act::New), Save(o, 1, Act::New)]);
        v.push(vec![Save(l, 0, Act::New), Save(o, 0, Act::New), quiet, Choose(0, l)]); v.push(vec![Save(0, 0, Act::New), Save(1, 0, Act::Delete), quiet, Choose(0, l)]);
        v.push(vec![Save(l, 0, Act::New), LoseDb(o)]); v.push(vec![Save(l, 1, Act::New), quiet, Save(l, 1, Act::Delete), Restore(o, 1)]);
        v.push(vec![Save(o, 0, Act::Delete), LoseDb(o)]); v.push(vec![Save(l, 1, Act::New), LoseDb(l)]); v.push(vec![Save(o, 1, Act::New), Save(o, 1, Act::Delete), Save(l, 0, Act::New)]);
        v.push(vec![Save(l, 0, Act::New), Sync([Some((13, Fault::Power { l: o, files: 1, db: 1, torn: false })), None])]);
    }
    v.push(vec![Save(0, 0, Act::New), Save(1, 0, Act::New)]); v
}
fn faults() -> Vec<Fault> {
    let mut v = vec![Fault::Cut];
    for l in 0..2 { for p in 0..PATHS { v.push(Fault::Busy { l, p }); v.push(Fault::Open { l, p }); for act in [Act::New, Act::Delete, Act::First] { v.push(Fault::Save { l, p, act }) } }
        for (files, db) in [(0, 0), (0, 1), (1, 0), (1, 1), (2, 1), (3, 1), (1, 3), (4, 0), (5, 1), (5, 4), (6, 1)] { v.push(Fault::Power { l, files, db, torn: false }); if files < 4 { v.push(Fault::Power { l, files, db, torn: true }) } } }
    v
}
/// `after`: what comes after the interrupted synchronization. Every `n`-th case, starting with `i`. Returns the number of runs, and the first finding.
pub fn sweep(bug: &'static str, after: &[Event], i: usize, n: usize) -> (u64, Option<(Vec<Event>, String)>) {
    let mut runs = 0; let mut at = 0;
    for pre in situations() { let mut w = World::new(bug); for &e in &pre { w.apply(e) } w.apply(Sync([None; 2])); let steps = w.steps;
        for f in faults() { for k in 0..steps { at += 1; if at % n != i { continue } runs += 1;
            let mut e = pre.clone(); e.push(Sync([Some((k, f)), None])); e.extend(after); if let Some(why) = run(bug, &e) { if bug.is_empty() || run("", &e).is_none() { return (runs, Some((e, why))) } } } } }
    (runs, None)
}
/// The same runs, for something else than looking for a finding.
pub fn each(after: &[Event], i: usize, n: usize, f: &mut dyn FnMut(&[Event])) {
    let mut at = 0; for pre in situations() { let mut w = World::new(""); for &e in &pre { w.apply(e) } w.apply(Sync([None; 2])); let steps = w.steps;
        for g in faults() { for k in 0..steps { at += 1; if at % n == i { let mut e = pre.clone(); e.push(Sync([Some((k, g)), None])); e.extend(after); f(&e) } } } }
}
/// What may come next: nothing, a save, an old disk image, the program again.
pub fn afters() -> Vec<Vec<Event>> { let q = Sync([None; 2]); vec![vec![], vec![Save(0, 0, Act::New)], vec![Save(1, 0, Act::New)], vec![Save(1, 0, Act::Delete)], vec![Save(0, 0, Act::Delete)], vec![q, Restore(0, 1)], vec![q, Restore(1, 1)], vec![Restore(0, 1)], vec![Restore(1, 1)], vec![Power(0, 1, 1, false)], vec![Power(1, 1, 1, false)], vec![Restore(1, 1), q, Restore(0, 1)], vec![q, Restore(1, 1), q, Restore(0, 1)]] }
