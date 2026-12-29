//! Searches that learn from what they saw: which places of the protocol and which relations between files, records and
//! batches (World::sketch) are rare. `Feedback` changes kept lists of events and runs them again from the start.
//! `Snapshot` goes on from kept worlds. Both keep the events since the start, so every finding replays like any other.
use crate::{events::{Event, Event::*}, hunt::Rng, sim::*};
use std::{collections::HashMap, time::{Duration, Instant}};
#[derive(Clone, Copy, PartialEq, Debug)] pub enum How { Swarm, Aimed, Feedback, Snapshot }
pub const HOWS: [(&str, How); 4] = [("swarm", How::Swarm), ("aimed", How::Aimed), ("feedback", How::Feedback), ("snapshot", How::Snapshot)];

/// An event that can do something in this world: an image that exists, a place inside a synchronization that is reached.
pub fn aimed(r: &mut Rng, w: &World, allowed: &[usize], paths: usize, calm: bool) -> Event {
    let act = |r: &mut Rng| [Act::New, Act::New, Act::Delete, Act::First, Act::Same][r.below(5)]; let kind = if allowed.is_empty() || r.below(2) == 0 { r.below(2) } else { allowed[r.below(allowed.len())] };
    let fault = |r: &mut Rng, n: usize, kind: usize| (r.below(n) as u32, match kind { 2 => match r.below(5) { 4 => Fault::Late, 0 => Fault::Busy { l: r.below(2), p: r.below(paths) }, 1 => Fault::Open { l: r.below(2), p: r.below(paths) }, _ => Fault::Cut }, 3 | 4 => Fault::Power { l: r.below(2), files: r.below(7) as u8, db: r.below(5) as u8, torn: r.below(3) == 0 }, _ => Fault::Save { l: r.below(2), p: r.below(paths), act: act(r) } });
    match kind {
        0 => Save(r.below(2), r.below(paths), if calm { Act::New } else { act(r) }), 1 => Sync([None; 2]),
        2..=5 => { let mut q = w.clone(); q.watch = false; q.apply(Sync([None; 2])); let n = (q.ops as usize).max(1); let a = fault(r, n, kind); let b = (r.below(3) == 0).then(|| { let k = allowed[r.below(allowed.len())].min(5); fault(r, n, k) }); Sync([Some(a), b]) }
        6 => { let l = r.below(2); match w.images(l) { 0 => Sync([None; 2]), n => Restore(l, r.below(n)) } } 7 => if r.below(2) == 0 { LoseDb(r.below(2)) } else { Prune(r.below(2)) },
        8 => { let c = w.cards(); let open: Vec<usize> = (0..PATHS).filter(|&p| c[p]).collect(); if open.is_empty() { Save(r.below(2), r.below(paths), act(r)) } else { Choose(open[r.below(open.len())], r.below(2)) } }
        _ => Power(r.below(2), r.below(7) as u8, r.below(5) as u8, r.below(3) == 0),
    }
}
fn kinds(r: &mut Rng) -> (Vec<usize>, usize, bool) { (match r.below(4) { 0 | 1 => (0..1 + r.below(2)).map(|_| 2 + r.below(8)).collect(), 2 => (2..10).filter(|_| r.below(2) == 0).collect(), _ => (2..10).collect() }, 1 + r.below(PATHS), r.below(3) == 0) }

struct Kept { events: Vec<Event>, world: Option<World>, rare: Vec<u32>, used: u32 }
struct Map { seen: HashMap<u32, u32>, kept: Vec<Kept>, most: usize }
impl Map {
    /// Counts what this event passed. Returns the tokens that were new.
    fn learn(&mut self, w: &mut World, kind: u32) -> Vec<u32> {
        let mut t: Vec<u32> = std::mem::take(&mut w.passed); for s in w.sketch() { t.push(s.wrapping_mul(0x9E3779B1) ^ kind) } t.sort_unstable(); t.dedup();
        t.into_iter().filter(|&x| { let n = self.seen.entry(x).or_insert(0); *n = n.saturating_add(1); *n == 1 }).collect()
    }
    fn keep(&mut self, events: &[Event], w: Option<&World>, rare: Vec<u32>) { let k = Kept { events: events.to_vec(), world: w.cloned(), rare, used: 0 }; if self.kept.len() < self.most { self.kept.push(k) } else { let (i, _) = self.kept.iter().enumerate().max_by_key(|(_, k)| k.used).unwrap(); self.kept[i] = k } }
    /// Of a few, the one whose rarest token was seen least, and that was used least.
    fn choose(&mut self, r: &mut Rng) -> usize { let n = self.kept.len(); let i = (0..4).map(|_| r.below(n)).min_by_key(|&i| { let k = &self.kept[i]; k.rare.iter().map(|t| self.seen[t]).min().unwrap_or(9).saturating_mul(1 + k.used) }).unwrap(); self.kept[i].used += 1; i }
}
fn kind(e: &Event) -> u32 { match e { Save(..) => 1, Sync([None, None]) => 2, Sync(_) => 3, Restore(..) => 4, LoseDb(_) => 5, Prune(_) => 6, Choose(..) => 7, Power(..) => 8 } }

/// A finding counts for a planted mistake only if the correct protocol passes the same events.
fn ours(bug: &'static str, e: &[Event]) -> bool { bug.is_empty() || crate::events::run("", e).is_none() }

/// `start`: kept cases to go on from, empty for a fair comparison. One thread until `end` or the first finding. `runs` counts checked ends.
pub fn search(how: How, bug: &'static str, seed: u64, end: Duration, longest: usize, start: &[Vec<Event>], most: u64) -> (u64, Duration, Option<(Vec<Event>, String)>) {
    let t = Instant::now(); let mut runs = 0; let r = &mut Rng::new(seed.wrapping_mul(1_000_003).wrapping_add(77)); let mut map = Map { seen: HashMap::new(), kept: vec![], most: 4000 }; let guided = matches!(how, How::Feedback | How::Snapshot);
    if guided { for list in start { let mut w = World::new(bug); w.watch = true; for i in 0..list.len() { w.apply(list[i]); if w.wrong.is_some() { break } let new = map.learn(&mut w, kind(&list[i])); if !new.is_empty() { map.keep(&list[..=i], (how == How::Snapshot).then_some(&w), new) } } } }
    while t.elapsed() < end && runs < most {
        runs += 1;
        if how == How::Swarm { let e = crate::hunt::random(&mut Rng::new((seed << 32) + runs), longest); if let Some(w) = crate::events::run(bug, &e).filter(|_| ours(bug, &e)) { return (runs, t.elapsed(), Some((e, w))) } continue }
        let (allowed, paths, calm) = kinds(r); let mut w = World::new(bug); w.watch = guided; let mut e: Vec<Event> = vec![]; let mut old: Vec<Event> = vec![];
        let fresh = !guided || map.kept.is_empty() || r.below(5) == 0; let mut more = 1 + r.below(longest);
        if !fresh { let i = map.choose(r); let k = &map.kept[i];
            if how == How::Snapshot { w = k.world.clone().unwrap(); w.watch = true; e = k.events.clone(); more = 1 + r.below(4) }
            else { old = k.events.clone(); match r.below(4) { 0 => {} 1 if old.len() > 1 => { old.remove(r.below(old.len())); } 2 => { let j = r.below(map.kept.len()); let o = &map.kept[j].events; let cut = r.below(old.len() + 1); old.truncate(cut); old.extend_from_slice(&o[r.below(o.len())..]) } _ => { let at = r.below(old.len()); old.truncate(at + 1); let keep = old.pop(); if let Some(Sync(f)) = keep { if f[0].is_some() && r.below(2) == 0 { old.push(Sync([f[1], None])) } } } } old.truncate(longest); more = 1 + r.below(3) } }
        let mut left = old.into_iter(); let mut i = 0;
        loop {
            let x = match left.next() { Some(x) => x, None => { if i == more { break } i += 1; aimed(r, &w, &allowed, paths, calm) } };
            e.push(x); w.apply(x); if w.wrong.is_some() { break }
            if guided { let new = map.learn(&mut w, kind(&x)); if !new.is_empty() && e.len() < longest + 4 { map.keep(&e, (how == How::Snapshot).then_some(&w), new) } }
        }
        w.watch = false; if let Some(why) = w.finish().filter(|_| ours(bug, &e)) { return (runs, t.elapsed(), Some((e, why))) }
    }
    if std::env::var("VERBOSE").is_ok() { eprintln!("{how:?}: {runs} runs, {} tokens, {} kept, lengths {:?}, rare {}", map.seen.len(), map.kept.len(), (1..=16).map(|n| map.kept.iter().filter(|k| k.events.len() == n).count()).collect::<Vec<_>>(), map.seen.values().filter(|&&n| n == 1).count()) }
    (runs, t.elapsed(), None)
}

/// How many planned events did something. Per kind: planned, happened, changed something.
pub fn effective(aim: bool, seed: u64, runs: u64, longest: usize) -> Vec<(&'static str, [u64; 3])> {
    let names = ["save", "sync with faults: faults", "restore", "losedb", "prune", "choose", "power"]; let mut n = vec![[0u64; 3]; 7];
    for k in 0..runs { let r = &mut Rng::new(seed + k + 1); let mut w = World::new(""); w.watch = true; let list = if aim { vec![] } else { crate::hunt::random(r, longest) }; let (allowed, paths, calm) = kinds(r); let len = if aim { 1 + r.below(longest) } else { list.len() };
        for i in 0..len { let e = if aim { aimed(r, &w, &allowed, paths, calm) } else { list[i] }; let before = (w.d.clone(), w.up); w.hit = [0; 2]; let had = if let Restore(l, x) = e { x < w.images(l) } else { true }; w.apply(e); w.passed.clear(); let changed = (w.d.clone(), w.up) != before; if w.wrong.is_some() { break }
            let at = match e { Save(..) => 0, Sync([None, None]) => continue, Sync(f) => { n[1][0] += f.iter().flatten().count() as u64; n[1][1] += w.hit[0] as u64; n[1][2] += w.hit[1] as u64; continue } Restore(..) => 2, LoseDb(_) => 3, Prune(_) => 4, Choose(..) => 5, Power(..) => 6 };
            n[at][0] += 1; n[at][1] += had as u64; n[at][2] += (had && changed) as u64 } }
    names.into_iter().zip(n).collect()
}

/// One mutation, step by step: how many runs reach the place, make a difference there, change the state afterwards, and are noticed.
pub fn stages(bug: &'static str, how: How, seed: u64, end: Duration, longest: usize) -> (u64, [u64; 4]) {
    let t = Instant::now(); let mut n = [0; 4]; let mut runs = 0; PROBE.set(bug);
    let active0 = || ACTIVE.get() > 0; let mut check = |e: &[Event]| { REACHED.set(0); ACTIVE.set(0); let (mut a, mut b) = (World::new(""), World::new(bug)); let mut apart = false; for &x in e { a.apply(x); b.apply(x); if !apart && a.d != b.d { apart = true } } if active0() && !apart { for x in [Sync([None; 2]), Choose(0, 0), Choose(1, 0), Sync([None; 2])] { a.apply(x); b.apply(x); apart |= a.d != b.d } } let reached = REACHED.get() > 0; let active = ACTIVE.get() > 0; if reached { n[0] += 1 } if active { n[1] += 1 } if apart { n[2] += 1 } if active && b.finish().is_some() { n[3] += 1 } active };
    if how == How::Swarm { while t.elapsed() < end { runs += 1; check(&crate::hunt::random(&mut Rng::new((seed << 32) + runs), longest)); } }
    else { let r = &mut Rng::new(seed.wrapping_mul(1_000_003) + 5); let mut pool: Vec<Vec<Event>> = vec![];      // aims at the place: keeps what reaches it and what makes a difference, and goes on from there
        while t.elapsed() < end { runs += 1; let (allowed, paths, calm) = kinds(r); let mut w = World::new(""); let mut e = vec![]; if !pool.is_empty() && r.below(3) > 0 { e = pool[r.below(pool.len())].clone(); if r.below(3) == 0 { e.remove(r.below(e.len())); } let cut = e.len() - r.below(e.len().min(2) + 1); e.truncate(cut); for &x in &e { w.apply(x) } }
            for _ in 0..1 + r.below(if e.is_empty() { longest } else { 3 }) { let x = aimed(r, &w, &allowed, paths, calm); w.apply(x); e.push(x) } if e.len() <= longest + 4 && check(&e) { if pool.len() < 500 { pool.push(e) } else { let i = r.below(500); pool[i] = e } } } }
    PROBE.set(""); (runs, n)
}
