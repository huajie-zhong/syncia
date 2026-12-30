//! Every order of a small set of events, breadth first: the first finding is a shortest one. The set can be a "theme",
//! so that few kinds of faults are combined deeply instead of all of them shallowly.
use crate::{events::Event, sim::*};
use std::{collections::{hash_map::DefaultHasher, HashSet}, hash::{Hash, Hasher}, sync::{atomic::{AtomicUsize, Ordering::Relaxed}, Mutex}};
#[derive(Clone, Copy, Debug)] pub enum Theme { Restore, Records, Power, PowerTwice, Race, All }
pub const THEMES: &[(&str, Theme, usize)] = &[("restore", Theme::Restore, 8), ("records", Theme::Records, 5), ("race", Theme::Race, 4), ("power", Theme::Power, 4), ("power-twice", Theme::PowerTwice, 4), ("all", Theme::All, 3)];
pub fn events(w: &World, t: Theme) -> Vec<Event> {
    use Event::*; let mut v = vec![]; let acts: &[Act] = if matches!(t, Theme::Restore) { &[Act::New] } else { &[Act::New, Act::Delete, Act::First] };
    for l in 0..2 { for &a in acts { v.push(Save(l, 0, a)) } } v.push(Sync([None; 2]));
    let mut quiet = w.clone(); quiet.apply(Sync([None; 2])); let n = quiet.steps;          // how many places a fault can hit
    if matches!(t, Theme::Restore | Theme::Records | Theme::All) { for l in 0..2 { for i in 0..w.images(l) { v.push(Restore(l, i)) } } }
    if matches!(t, Theme::Records | Theme::All) { for l in 0..2 { v.push(LoseDb(l)); v.push(Prune(l)); v.push(Choose(0, l)) } for k in 0..n { v.push(Sync([Some((k, Fault::Cut)), None])) } }
    if matches!(t, Theme::Power | Theme::PowerTwice | Theme::All) {
        for l in 0..2 { for (files, db, torn) in [(0, 0, false), (0, 1, false), (1, 0, false), (1, 1, false), (2, 1, false), (3, 1, false), (1, 1, true)] { if matches!(t, Theme::PowerTwice) && files > 1 { continue } for k in 0..n { v.push(Sync([Some((k, Fault::Power { l, files, db, torn })), None])) } } } }
    if matches!(t, Theme::Race) { for l in 0..2 { for &act in acts { for k in 0..n { v.push(Sync([Some((k, Fault::Save { l, p: 0, act })), None])) } } } }
    v
}
fn mark(w: &World) -> u64 { let mut h = DefaultHasher::new(); w.key().hash(&mut h); h.finish() }
/// Returns the visited states, and the first finding. On all cores, one number of events after the other.
pub fn explore(bug: &'static str, t: Theme, depth: usize, most: usize) -> (usize, usize, Option<(Vec<Event>, String)>) {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let seen: [Mutex<HashSet<u64>>; 64] = std::array::from_fn(|_| Mutex::default());
    let count = AtomicUsize::new(0);
    let mut now = vec![(World::new(bug), vec![])];
    for d in 1..=depth {
        let (at, found, next) = (AtomicUsize::new(0), Mutex::new(None::<(usize, Vec<Event>, String)>), Mutex::new(vec![]));
        std::thread::scope(|s| for _ in 0..threads { s.spawn(|| { let mut mine = vec![]; loop {
            let i = at.fetch_add(1, Relaxed); let Some((w, trail)) = now.get(i) else { break };
            // A finding of an earlier one counts, so that the result is always the same.
            if count.load(Relaxed) >= most || found.lock().unwrap().as_ref().is_some_and(|f| f.0 < i) { break }
            for e in events(w, t) {
                let mut n: World = w.clone(); n.apply(e); if n.key_same(w) { continue }
                let trail = || { let mut tr: Vec<Event> = trail.clone(); tr.push(e); tr };
                let mut why = n.wrong.clone();
                if why.is_none() { let m = mark(&n); if !seen[m as usize % 64].lock().unwrap().insert(m) { continue } count.fetch_add(1, Relaxed); why = n.finish() }
                if let Some(why) = why { let mut f = found.lock().unwrap(); if f.as_ref().is_none_or(|f| i < f.0) { *f = Some((i, trail(), why)) } break }
                if d < depth { mine.push((n, trail())) }
            }
        } next.lock().unwrap().extend(mine) }); });
        let n = count.load(Relaxed);
        if let Some((_, e, why)) = found.into_inner().unwrap() { return (n, d, Some((e, why))) }
        if n >= most { return (n, d - 1, None) }
        now = next.into_inner().unwrap(); if now.is_empty() { return (n, d, None) }
    }
    (count.into_inner(), depth, None)
}
