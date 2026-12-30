//! Writes down what every commit of the core does to one file, so that `tla/rules.py` can check it against the rules
//! that are proved there. Only the records count: what the core knows is what it acts on. Steps that differ only in names
//! of versions and checkpoints are one line.
use crate::{events::Event, lap::Lap, sim::*};
use std::{cell::RefCell, collections::{BTreeMap, HashMap, HashSet}};
use syncia_core::{Change, Id, LogOp, MemDb, Note, Offer, Side};

/// One file on one laptop. Versions: 0 is no file. -1: none.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct State { pub file: i64, pub agreed: i64, pub point: i64, pub offer: i64, pub offered: i64, pub card: bool, pub ask: u8, pub past: bool, pub chain: Vec<i64> }
type All = [State; PATHS];
fn id(i: Id) -> i64 { i.0 as i64 }
pub fn state(db: &MemDb, p: usize) -> State {
    let r = db.row(&path(p)); let name = path(p); let file = text(r.here()) as i64;
    let offered = db.head.offer.as_ref().map_or(-1, |o| o.puts.iter().find(|x| x.path == name).map(|x| text(x.new) as i64).or_else(|| o.notes.iter().find_map(|n| match n { Note::Same { path, version } if *path == name => Some(text(*version) as i64), _ => None })).unwrap_or(-2));      // -2: nothing said about this file
    State { file, agreed: r.agreed.map_or(-1, |v| text(v) as i64), point: db.head.point.map_or(-1, id), offer: db.head.offer.as_ref().map_or(-1, |o| id(o.id)), offered, card: r.card.is_some(), ask: if r.doubt { 1 } else if !r.lost.is_empty() { 2 } else { 0 }, past: db.past().any(|x| x.path == name), chain: db.points().map(id).collect() }
}
fn all(db: &MemDb) -> All { std::array::from_fn(|p| state(db, p)) }
#[derive(Clone, Debug)]
struct Sent { boots: u32, by: usize, before: All, said: [String; PATHS], done: Option<All> }
#[derive(Clone, Debug, Default)]
pub struct Follow { boots: [u32; 2], recent: [Vec<All>; 2], sent: BTreeMap<i64, Sent>, status: [Option<Box<All>>; 2], pub events: String }
thread_local! { static SEEN: RefCell<(HashSet<u64>, Vec<(String, String)>, u64)> = Default::default(); }
/// The different steps so far, each with the events that led to it first, and how many steps there were.
pub fn take() -> (Vec<(String, String)>, u64) { SEEN.with(|s| { let mut s = s.borrow_mut(); s.0.clear(); (std::mem::take(&mut s.1), std::mem::take(&mut s.2)) }) }

/// What an offer says about a file.
pub fn words(o: &Offer, p: usize) -> String {
    let name = path(p); let mut said = o.notes.iter().find_map(|n| match n { Note::Same { path, .. } if *path == name => Some("same".to_string()), Note::Ask { path, forget, .. } if *path == name => Some(if *forget { "ask-forget" } else { "ask" }.to_string()), Note::Decided { path, keep, .. } if *path == name => Some(format!("decided{}", (*keep == Side::Follower) as u8)), _ => None }).unwrap_or("-".into());
    if o.puts.iter().any(|x| x.path == name) { said = "put".into() } if o.whole { said += "+whole" } said
}
/// Writes a step down, once for each checkpoint that somebody knows. `states`: before and after, the other laptop, and what this one said at the start.
pub fn write(kind: &str, l: usize, boot: u8, said: &str, states: [Option<&State>; 4], how: &dyn Fn() -> String) {
    let [a, _, other, early] = states;
    let points: HashSet<i64> = states.iter().flatten().flat_map(|s| s.chain.iter().copied()).chain([-5]).collect();
    let shared = |x: Option<&State>, y: Option<&State>| x.zip(y).is_some_and(|(x, y)| x.chain.iter().any(|c| y.chain.contains(c)));
    let head = format!("{kind} {l} {boot} {said} {} {}", shared(other, a) as u8, shared(other, early) as u8);
    for q in points {
        let (mut v, mut c): (HashMap<i64, i64>, HashMap<i64, i64>) = Default::default();
        let mut line = head.clone(); let mut name = |m: &mut HashMap<i64, i64>, x: i64| if x <= 0 { x } else { let n = m.len() as i64 + 1; *m.entry(x).or_insert(n) };
        for s in states { match s { None => line += " | -", Some(s) => { let pt = |c: &mut HashMap<i64, i64>, name: &mut dyn FnMut(&mut HashMap<i64, i64>, i64) -> i64, x: i64| if x < 0 { x } else { name(c, x + 1) }; let z = [name(&mut v, s.file), name(&mut v, s.agreed), pt(&mut c, &mut name, s.point), pt(&mut c, &mut name, s.offer), name(&mut v, s.offered), s.card as i64, s.ask as i64, s.past as i64, s.chain.contains(&q) as i64]; line += " |"; for x in z { line += &format!(" {x}") } } } }
        let q = if q < 0 { -5 } else { name(&mut c, q + 1) }; line += &format!(" | {q}");
        SEEN.with(|s| { let mut s = s.borrow_mut(); s.2 += 1; let h = { use std::hash::{Hash, Hasher}; let mut h = std::collections::hash_map::DefaultHasher::new(); line.hash(&mut h); h.finish() }; if s.0.insert(h) { let e = how(); s.1.push((line, e)) } })
    }
}

impl Follow {
    pub fn status(&mut self, l: usize, db: &MemDb) { self.status[l] = Some(Box::new(all(db))) }
    pub fn commit(&mut self, l: usize, old: &MemDb, new: &MemDb, change: &Change, boot: u8) {
        let (a, b) = (all(old), all(new)); let mut late = false; if boot > 0 { self.boots[l] += 1; self.recent[l].clear(); } let mut other: [Option<State>; PATHS] = Default::default(); let mut early: [Option<State>; PATHS] = Default::default(); let mut said: [String; PATHS] = std::array::from_fn(|_| "-".into());
        let passed = change.log.iter().find_map(|o| if let LogOp::Pass(i) = o { Some(id(*i)) } else { None });
        let kind = if let Some(n) = passed {
            let Some(s) = self.sent.get_mut(&n) else { return };
            said = s.said.clone();
            if s.by != l { for p in 0..PATHS { other[p] = Some(s.before[p].clone()); early[p] = self.status[l].as_ref().map(|s| s[p].clone()) } s.done = Some(b.clone()); self.status[l] = Some(Box::new(b.clone())); "receive" }
            else { let Some(done) = &s.done else { println!("ANSWER WITHOUT A LANDING: {}", self.events); return }; for p in 0..PATHS { other[p] = Some(done[p].clone()) } late = s.boots != self.boots[l]; "answer" }
        } else if let (Some(o), true) = (&change.head.offer, change.head.offer != old.head.offer) {
            let mut before = a.clone();
            for p in 0..PATHS { let name = path(p);
                if let Some(x) = o.puts.iter().find(|x| x.path == name) { let new = text(x.new) as i64; if let Some(s) = self.recent[l].iter().rev().find(|s| s[p].file == new && s[p].agreed == a[p].agreed) { before[p] = s[p].clone() } }
                said[p] = words(o, p) }
            self.sent.insert(id(o.id), Sent { boots: self.boots[l], by: l, before, said: said.clone(), done: None }); "offer"
        } else if change.head.offer.is_none() && old.head.offer.is_some() { let n = id(old.head.offer.as_ref().unwrap().id); if self.sent.get(&n).is_some_and(|s| s.done.is_some()) { "withdraw-landed" } else { "withdraw" } }
        else if change.log.iter().any(|o| matches!(o, LogOp::Forget)) { "forget" } else { "local" };
        if passed.is_some() { self.recent[l].clear() } else if self.recent[l].is_empty() { self.recent[l].push(a.clone()) } self.recent[l].push(b.clone()); let boot = if late { 1 } else { boot };
        for p in 0..PATHS {
            write(kind, l, boot, &said[p], [Some(&a[p]), Some(&b[p]), other[p].as_ref(), early[p].as_ref()], &|| format!("{} @{p}", self.events))
        }
    }
}
/// Without what the proof does not speak of: damaged contents, a folder that comes back empty, and a list that is shortened.
pub fn proved(e: &[Event]) -> Vec<Event> {
    let whole = |f: Fault| if let Fault::Power { l, files, db, .. } = f { Fault::Power { l, files: if files == 6 { 1 } else { files }, db, torn: false } } else { f };
    e.iter().filter(|e| !matches!(e, Event::Prune(_))).map(|&e| match e { Event::Sync(f) => Event::Sync(f.map(|f| f.map(|(k, f)| (k, whole(f))))), Event::Power(l, f, d, _) => Event::Power(l, if f == 6 { 1 } else { f }, d, false), e => e }).collect()
}
/// Runs these events to the end and writes every step down.
pub fn follow(bug: &'static str, e: &[Event]) {
    let mut w = World::new(bug); w.follow = Some(Box::new(Follow { events: e.iter().map(|e| e.to_string()).collect::<Vec<_>>().join(", "), ..Default::default() }));
    for &e in e { w.apply(e) } w.finish();
}
impl Lap<'_> {
    /// Around a commit, if somebody follows.
    pub fn followed(&mut self, change: Change) {
        if self.w.follow.is_none() { return self.w.d[self.l].commit(change) }
        let old = self.w.d[self.l].db().clone(); self.w.d[self.l].commit(change.clone()); let new = self.w.d[self.l].db().clone(); let boot = if self.w.up[self.l] { 0 } else { 1 + self.w.crashed[self.l] as u8 }; let mut f = self.w.follow.take().unwrap(); f.commit(self.l, &old, &new, &change, boot); self.w.follow = Some(f)
    }
}
