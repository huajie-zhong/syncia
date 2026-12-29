//! Every order of a small set of events, breadth first: the first finding is a shortest one. The set can be a "theme",
//! so that few kinds of faults are combined deeply instead of all of them shallowly.
use crate::{events::Event, sim::*};
use std::{collections::{hash_map::DefaultHasher, HashSet}, hash::{Hash, Hasher}};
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
/// Returns the visited states, and the first finding.
pub fn explore(bug: &'static str, t: Theme, depth: usize, most: usize) -> (usize, usize, Option<(Vec<Event>, String)>) {
    let mut seen = HashSet::new(); let mut now = vec![(World::new(bug), vec![])]; let mut left = most;
    for d in 1..=depth { let mut next = vec![];
        for (w, trail) in &now { for e in events(w, t) {
            let mut n: World = w.clone(); n.apply(e); if n.key_same(w) { continue }
            let mut tr: Vec<Event> = trail.clone(); tr.push(e); if let Some(why) = n.wrong.clone() { return (seen.len(), d, Some((tr, why))) }
            if seen.insert(mark(&n)) { if let Some(why) = n.finish() { return (seen.len(), d, Some((tr, why))) } if d < depth { next.push((n, tr)) } left -= 1; if left == 0 { return (seen.len(), d - 1, None) } }
        } }
        now = next; if now.is_empty() { return (seen.len(), d, None) } }
    (seen.len(), depth, None)
}
