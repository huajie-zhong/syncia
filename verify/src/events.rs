//! Events as text, how each is carried out, and the check at the end of a run. Every list of events is a valid run;
//! what does not apply is skipped, so events can be removed freely when a counterexample is made smaller.
use crate::sim::*;
use std::{fmt, str::FromStr};
#[derive(Clone, Copy, PartialEq, Eq, Hash)] pub enum Event { Save(usize, usize, Act), Sync([Option<(u32, Fault)>; 2]), Restore(usize, usize), LoseDb(usize), Prune(usize), Choose(usize, usize), Power(usize, u8, u8, bool) }
use Event::*;
impl World {
    pub fn cards(&self) -> [bool; PATHS] { std::array::from_fn(|p| (0..2).any(|l| self.d[l].carded(p))) }
    fn sync(&mut self, plan: Vec<(u32, Fault)>) {
        self.start(plan); self.running = true; let was = [0, 1].map(|l| self.d[l].db().head.point); let done = self.round().is_some(); let interrupted = self.interrupted; self.steps = self.ops; self.running = false; self.start(vec![]); for l in 0..2 { if self.up[l] { self.settled(l) } }
        for p in 0..PATHS { for l in 0..2 { if self.d[l].carded(p) && self.d[l].live(p) == 0 { self.oracle.says_gone(l, p) } } }
        if done && !interrupted { let told = (0..2).all(|l| self.d[l].db().head.point != was[l]); if told { let r = self.same_memory(); self.fail(r) } for p in 0..PATHS { let card = self.cards()[p]; if !card && self.d.iter().all(|d| d.live(p) == 0) { for l in 0..2 { self.oracle.gone_too(l, p) } } let r = self.oracle.met(p, card, self.d.iter().any(|d| d.row(p).doubt), told, |l, c| self.d[l].notes(p, c), |l, c| self.d[l].kept(c)); self.fail(r);
            if !card && self.d[0].live(p) != self.d[1].live(p) && !self.d.iter().any(|d| d.held(p)) {      // a file that a program still has open waits
                self.fail(Err(format!("path {p} differs after a quiet synchronization and nobody says so"))) }
            for l in 0..2 { if self.d[l].row(p).card.is_some_and(|c| text(c) != self.d[1 - l].live(p)) { self.fail(Err(format!("the card on laptop {l}, path {p} shows something the other laptop does not have"))) } } } }
    }
    /// After a round with news each knows every past version that the other counts as told. A gap shows only much later, as a deleted file that comes back.
    fn same_memory(&self) -> Result<(), String> {
        let db = [0, 1].map(|l| self.d[l].db()); if self.pruned || db[0].head.point != db[1].head.point { return Ok(()) }
        for l in 0..2 { if let Some(x) = db[l].past().find(|x| x.told.is_some() && !db[1 - l].past().any(|y| (&y.path, y.hash) == (&x.path, x.hash)) && { let r = self.d[1 - l].row(number(&x.path)); r.agreed != Some(Some(x.hash)) && !r.lost.contains(&x.hash) }) { return Err(format!("laptop {l} thinks that the other one knows of the past version {} of path {}", text(Some(x.hash)), number(&x.path))) } }
        Ok(())
    }
    pub fn apply(&mut self, e: Event) {
        if self.wrong.is_some() { return } self.remember(); let was = [0, 1].map(|l| { let db = self.d[l].db(); db.points().chain(db.head.offer.as_ref().map(|o| o.id)).collect::<Vec<_>>() });
        match e {
            Save(l, p, a) => self.save(l, p, a), Sync(f) => self.sync(f.into_iter().flatten().collect()), Restore(l, n) => { self.pruned = true; self.restore(l, n) } LoseDb(l) => self.lose_db(l), Prune(l) => { self.pruned = true; self.with(l, |e, lap| e.forget(lap)); } Power(l, f, d, t) => self.power(l, f, d, t),
            Choose(p, x) => if !(self.d[x].live(p) >= crate::oracle::GARBAGE && self.d[1 - x].live(p) < crate::oracle::GARBAGE) && self.choose(p, x) { self.oracle.answered(p); for l in 0..2 { if self.d[l].live(p) == 0 { self.oracle.accepts_gone(l, p) } } if self.d[0].live(p) == self.d[1].live(p) && self.oracle.now(p).0 == self.oracle.now(p).1 { return } let c = self.d[x].live(p); let t = self.oracle.choose(p, x, c); self.retag(x, p, t) }
        }
        for l in 0..2 { let know: Vec<(usize, u16, u8)> = (0..PATHS).flat_map(|p| self.oracle.deletions(l, p).map(move |(d, c)| (p, d, c))).collect(); let d = &mut self.d[l]; d.learned.retain(|x| know.contains(&(x.0, x.1, x.2))); for k in know { if !d.learned.iter().any(|x| x.1 == k.1) { d.learned.push((k.0, k.1, k.2, was[l].clone())) } } }
        if e == Sync([None; 2]) && self.up == [true; 2] { let r = self.complete(); self.fail(r) }
    }
    /// The list of past versions is complete since each checkpoint in it. An old image that passed the same checkpoint relies on that when it still has a file which was deleted since.
    fn complete(&self) -> Result<(), String> {
        for l in 0..2 { let d = &self.d[l]; let db = d.db(); for (p, _, c, before) in &d.learned { let r = d.row(*p); if r.card.is_none() && r.agreed.map(text) != Some(*c) && !r.lost.iter().any(|&h| text(Some(h)) == *c) && !db.past().any(|x| number(&x.path) == *p && text(Some(x.hash)) == *c) && before.iter().any(|&x| db.points().any(|y| y == x)) { return Err(format!("laptop {l} knows that {c} of path {p} was deleted, but its list since that checkpoint does not say so")) } } }
        Ok(())
    }
    /// People stop, faults stop: everything must come to an end, with equal files after all questions are answered.
    pub fn finish(&self) -> Option<String> {
        let mut w = self.clone(); for d in &mut w.d { d.close() } for _ in 0..2 { w.apply(Sync([None; 2])) }
        for p in 0..PATHS { for x in [self.next as usize % 2, 1 - self.next as usize % 2] { if !(0..2).any(|l| w.d[l].row(p).choice.is_some()) { w.apply(Choose(p, x)) } } } for _ in 0..2 { w.apply(Sync([None; 2])) }
        if w.wrong.is_none() && (w.cards() != [false; PATHS] || (0..PATHS).any(|p| w.d[0].live(p) != w.d[1].live(p))) { w.wrong = Some("does not come to rest: files differ or a question returns".into()) } if w.wrong.is_none() { w.wrong = w.untold_save() } w.wrong
    }
}
pub fn run(bug: &'static str, events: &[Event]) -> Option<String> { let mut w = World::new(bug); for &e in events { w.apply(e) } w.finish() }

impl fmt::Display for Event { fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { match self {
    Save(l, p, a) => write!(f, "save {l} {p} {a:?}"), Restore(l, n) => write!(f, "restore {l} {n}"), LoseDb(l) => write!(f, "losedb {l}"), Prune(l) => write!(f, "prune {l}"), Choose(p, x) => write!(f, "choose {p} {x}"), Power(l, a, b, t) => write!(f, "power {l} {a} {b} {t}"),
    Sync(x) => { write!(f, "sync")?; for (k, g) in x.iter().flatten() { match g { Fault::Cut => write!(f, " @{k} cut")?, Fault::Late => write!(f, " @{k} late")?, Fault::Busy { l, p } => write!(f, " @{k} busy {l} {p}")?, Fault::Open { l, p } => write!(f, " @{k} open {l} {p}")?, Fault::Save { l, p, act } => write!(f, " @{k} save {l} {p} {act:?}")?, Fault::Power { l, files, db, torn } => write!(f, " @{k} power {l} {files} {db} {torn}")? } } Ok(()) }
} } }
impl fmt::Debug for Event { fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { write!(f, "{self}") } }
impl FromStr for Event { type Err = String; fn from_str(s: &str) -> Result<Self, String> {
    let bad = || format!("not an event: {s}"); let mut t = s.split_whitespace(); let name = t.next().ok_or_else(bad)?;
    fn n(t: &mut std::str::SplitWhitespace) -> Result<u32, String> { t.next().and_then(|x| x.parse().ok()).ok_or("number expected".into()) }
    fn act(t: &mut std::str::SplitWhitespace) -> Result<Act, String> { Ok(match t.next() { Some("New") => Act::New, Some("First") => Act::First, Some("Delete") => Act::Delete, Some("Same") => Act::Same, _ => return Err("act expected".into()) }) }
    fn yes(t: &mut std::str::SplitWhitespace) -> bool { t.next() == Some("true") }
    let t = &mut t; Ok(match name { "save" => Save(n(t)? as usize, n(t)? as usize, act(t)?), "restore" => Restore(n(t)? as usize, n(t)? as usize), "losedb" => LoseDb(n(t)? as usize), "prune" => Prune(n(t)? as usize), "choose" => Choose(n(t)? as usize, n(t)? as usize), "power" => Power(n(t)? as usize, n(t)? as u8, n(t)? as u8, yes(t)),
        "sync" => { let mut x = [None; 2]; let mut i = 0; while let Some(k) = t.next() { let k = k.strip_prefix('@').and_then(|k| k.parse().ok()).ok_or_else(bad)?;
            let g = match t.next() { Some("cut") => Fault::Cut, Some("late") => Fault::Late, Some("busy") => Fault::Busy { l: n(t)? as usize, p: n(t)? as usize }, Some("open") => Fault::Open { l: n(t)? as usize, p: n(t)? as usize }, Some("save") => Fault::Save { l: n(t)? as usize, p: n(t)? as usize, act: act(t)? }, Some("power") => Fault::Power { l: n(t)? as usize, files: n(t)? as u8, db: n(t)? as u8, torn: yes(t) }, _ => return Err(bad()) }; if i == 2 { return Err(bad()) } x[i] = Some((k, g)); i += 1 } Sync(x) }
        _ => return Err(bad()) })
} }
