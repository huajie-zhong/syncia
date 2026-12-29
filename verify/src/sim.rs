//! Simulated laptops: disk with a write cache, database, network, people who save files at any moment.
//! Every operation of the protocol passes `op`, and there anything may happen.
use crate::{oracle::{Oracle, Tag, GARBAGE}, protocol::{Db, Message, Pack}};
use std::{collections::BTreeMap, sync::Arc};
pub const PATHS: usize = 2;
/// Path 0 exists on both laptops when they start, path 1 never existed.
pub const START: [u8; PATHS] = [1, 0];
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)] pub struct Blob { pub c: u8, pub tag: Tag }
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)] pub enum Name { Live(usize), New(u32, usize), Out(u32, usize), Kept(u32), Ready(u32) }
#[derive(Clone, PartialEq, Eq, Hash, Debug)] enum Op { Write(Name, Blob), Move(Name, Name), Remove(Name) }
thread_local! { pub static PROBE: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") }; pub static REACHED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) }; pub static ACTIVE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) }; }
type Files = BTreeMap<Name, Blob>;
fn play(f: &mut Files, op: &Op) { match op { Op::Write(n, b) => { f.insert(*n, *b); } Op::Move(a, b) => if let Some(x) = f.remove(a) { f.insert(*b, x); }, Op::Remove(n) => { f.remove(n); } } }

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Disk { files: Files, safe: Files, log: Vec<Op>, mark: usize, db: Vec<Db>, db_before: Db, busy: Option<usize>, held: Option<(usize, Name)>, packs: Vec<(Pack, bool)>, aside: u32, flushes: u32 }     // safe: durable whatever happens; log up to mark: flushed once, which NTFS can still lose; db: the first is durable, the last is current
impl Disk {
    pub fn get(&self, n: Name) -> Option<Blob> { self.files.get(&n).copied() }
    pub fn live(&self, p: usize) -> u8 { self.get(Name::Live(p)).map_or(0, |b| b.c) }
    pub fn drop_file(&mut self, n: Name) { self.log(Op::Remove(n)) }
    fn log(&mut self, op: Op) { if let Some((p, n)) = self.held { match &op { Op::Move(a, b) if *a == n => self.held = Some((p, *b)), Op::Remove(a) if *a == n => self.held = None, _ => {} } } play(&mut self.files, &op); self.log.push(op) }
    /// A program has the file open, wherever it was moved: Windows refuses to open it alone, Linux refuses a lease (measured, tools/inuse).
    pub fn in_use(&self, n: Name) -> bool { self.held.is_some_and(|h| h.1 == n) }
    fn hold(&mut self, p: usize) { self.held = self.files.contains_key(&Name::Live(p)).then_some((p, Name::Live(p))) }
    pub fn close(&mut self) { self.held = None }
    pub fn write(&mut self, n: Name, b: Blob) { self.log(Op::Write(n, b)) }
    /// Another program had the file open before (until the synchronization ends).
    pub fn busy(&self, p: usize) -> bool { self.busy == Some(p) }
    /// Rename; `replace` false: only if the target is free.
    pub fn rename(&mut self, a: Name, b: Name, replace: bool) -> bool { if !self.files.contains_key(&a) || !replace && self.files.contains_key(&b) { return false } self.log(Op::Move(a, b)); true }
    pub fn put_aside(&mut self, n: Name) -> Name { while self.files.contains_key(&Name::Kept(self.aside)) || self.safe.contains_key(&Name::Kept(self.aside)) { self.aside += 1 } let to = Name::Kept(self.aside); self.log(Op::Move(n, to)); to }
    pub fn outs(&self) -> Vec<(u32, usize)> { self.files.keys().filter_map(|n| if let Name::Out(id, p) = n { Some((*id, *p)) } else { None }).collect() }
    /// Old versions of finished batches go to history, and the leftovers go.
    pub fn release(&mut self, upto: u32, last: u32, stay: &[(u32, usize)]) { let old = |id: u32, d: &Self| id <= upto || id != last && d.packs.iter().all(|k| k.0.id != id); for (id, p) in self.outs() { if old(id, self) && !stay.contains(&(id, p)) { self.put_aside(Name::Out(id, p)); } } for n in self.files.keys().copied().collect::<Vec<_>>() { if matches!(n, Name::New(id, _) | Name::Ready(id) if old(id, self)) { self.log(Op::Remove(n)) } } }
    /// Windows confirms this, yet a cut that tears a later write to the journal can take it back. Only the next flush makes it sure (measured, tools/powercut).
    pub fn flush_files(&mut self) { for op in self.log.drain(..self.mark) { play(&mut self.safe, &op) } self.mark = self.log.len(); self.flushes += 1 }
    /// A flush after which everything flushed before it is safe from that.
    pub fn harden(&mut self) { self.flush_files(); self.db_before = self.db[0].clone(); let done = self.db_before.released; self.packs.retain(|p| p.0.id > done) }
    pub fn unsure(&self) -> bool { self.db.len() > 1 || self.db[0] != self.db_before }
    /// No slot is in use, and none can come back.
    pub fn moved_for_good(&self) -> bool { self.outs().is_empty() && self.log.iter().all(|o| !matches!(o, Op::Move(..))) }
    /// Batches up to this one are given up, whatever a power cut does.
    pub fn sure(&self) -> u32 { self.db_before.released }
    /// A disk image is on the disk as a whole.
    fn settle(&mut self) { self.safe = self.files.clone(); self.log.clear(); self.mark = 0; self.flush_db(); self.db_before = self.db().clone(); self.flush_packs(); self.busy = None; self.held = None }
    pub fn db_dirty(&self) -> bool { self.db.len() > 1 }
    pub fn db(&self) -> &Db { self.db.last().unwrap() }
    pub fn commit(&mut self, d: Db) { self.db.push(d) }
    pub fn flush_db(&mut self) { let d = self.db.pop().unwrap(); self.db.truncate(1); self.db_before = self.db.pop().unwrap_or(d.clone()); self.db = vec![d] }
    /// The batches that are not given up. Older ones stay on the disk until their space is needed.
    pub fn packs(&self) -> Vec<Pack> { self.packs.iter().filter(|p| p.0.id > self.db().released).map(|p| p.0.clone()).collect() }
    pub fn add_pack(&mut self, p: Pack) { self.packs.push((p, false)) }
    pub fn flush_packs(&mut self) { self.packs.iter_mut().for_each(|p| p.1 = true) }
    fn has(&self, c: u8) -> bool { self.files.values().any(|b| b.c == c) || self.packs.iter().any(|p| p.0.items.iter().any(|i| i.blob.c == c)) }
}

/// What can happen inside a synchronization, just before its k-th operation.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)] pub enum Fault { Cut, Busy { l: usize, p: usize }, Open { l: usize, p: usize }, Late, Power { l: usize, files: u8, db: u8, torn: bool }, Save { l: usize, p: usize, act: Act } }
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)] pub enum Act { New, First, Delete, Same }      // Same: a program saves into the file that it had opened, and closes it
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)] pub struct Stop;
pub type R<T> = Result<T, Stop>;

#[derive(Clone, Debug)]
pub struct World {
    pub d: [Disk; 2], pub oracle: Oracle, pub up: [bool; 2], pub crashed: [bool; 2], pub next: u32, pub wrong: Option<String>, pub bug: &'static str,
    torn: bool, fresh: u8, past: [Vec<Arc<(Disk, crate::oracle::Side, bool)>>; 2], pub ops: u32, plan: Vec<(u32, Fault)>, cut: bool, pub interrupted: bool, any: Blob, dead: [bool; 2], compared: (usize, Vec<(u16, u16)>), untold: Vec<(u32, usize, u16, u16)>, joins: Vec<(u32, u16, usize)>, cuts: u8, flaws: u8, emptied: Option<usize>, stray: Vec<(usize, usize, u8)>, over: Vec<u8>, wire: [Option<Box<Message>>; 2], pub running: bool, at_flush: [(u32, Vec<u16>); 2], before_flush: [Vec<u16>; 2],
    /// Only for the guided searches: which places were passed, and which faults hit. Never part of the state.
    pub watch: bool, pub passed: Vec<u32>, at: u32, pub hit: [u32; 2],
}
impl World {
    pub fn new(bug: &'static str) -> Self {
        let (oracle, tags) = Oracle::new(&START); let files: Files = tags.iter().enumerate().filter(|x| START[x.0] != 0).map(|(p, &tag)| (Name::Live(p), Blob { c: 1, tag })).collect();
        let first = oracle.side[0].now.clone(); let any = files[&Name::Live(0)]; let d = Disk { safe: files.clone(), files, log: vec![], mark: 0, db: vec![Db::start(PATHS)], db_before: Db::start(PATHS), busy: None, held: None, packs: vec![], aside: 0, flushes: 0 };
        World { d: [d.clone(), d], oracle, up: [true; 2], crashed: [false; 2], next: 1, wrong: None, bug, torn: false, fresh: 2, past: [vec![], vec![]], ops: 0, plan: vec![], cut: false, interrupted: false, any, dead: [false; 2], compared: (0, vec![]), untold: vec![], joins: vec![], cuts: 0, flaws: 0, emptied: None, stray: vec![], over: vec![], wire: [None, None], running: false, before_flush: [first.clone(), first.clone()], at_flush: [(0, first.clone()), (0, first)], watch: false, passed: vec![], at: 0, hit: [0; 2] }
    }
    pub fn has(&self, bug: &str) -> bool { !self.bug.is_empty() && self.bug.split('+').any(|b| b == bug) }
    /// A planted mistake in one expression. Counts how often the place is reached, and how often the mistake makes a difference there.
    pub fn pick<T: PartialEq>(&self, name: &str, right: T, wrong: T) -> T { if PROBE.get() == name { REACHED.set(REACHED.get() + 1); if right != wrong { ACTIVE.set(ACTIVE.get() + 1) } } if self.has(name) { wrong } else { right } }
    /// For the message "no file": no tag is meant.
    pub fn blank(&self) -> Blob { self.d.iter().flat_map(|d| d.files.values().chain(d.safe.values())).next().copied().unwrap_or(self.any) }
    /// Read while a program was writing: a mix that nobody saved.
    pub fn mixed(&mut self, l: usize, p: usize) -> Blob { self.flaws = (self.flaws + 1) % 50; let c = GARBAGE + self.flaws; Blob { c, tag: self.oracle.garbage(l, p, c) } }
    pub fn id(&mut self) -> u32 { self.next += 1; self.next - 1 }
    pub fn fail(&mut self, r: Result<(), String>) { if let Err(e) = r { self.wrong.get_or_insert(e); } }
    /// A swap was interrupted between "old one out" and "new one in": the old file.
    fn half(&self, l: usize, p: usize) -> Option<Blob> { let d = &self.d[l]; let (id, i) = d.packs.iter().rev().find_map(|k| k.0.items.iter().find(|i| i.p == p && !i.refused).map(|i| (k.0.id, i)))?; let out = d.get(Name::Out(id, p)); if i.blob.c != 0 { out.filter(|_| d.get(Name::New(id, p)).is_some()) } else { out.filter(|b| b.c != i.base) } }
    pub fn save(&mut self, l: usize, p: usize, act: Act) {
        self.note_flushes();
        let live = Name::Live(p); let was = self.d[l].live(p);
        if act == Act::Same { let held = self.d[l].held.take(); if let Some((q, n)) = held { if n != Name::Live(q) { self.astray(l, q, n); return } return self.save(l, q, Act::New) } }
        let c = match act { Act::New | Act::Same => { self.fresh += 1; self.fresh - 1 } Act::First => 1, Act::Delete => 0 };
        if c == was || !self.up[l] && act == Act::First { return }                                         // the program would see by the file's times that this is a new save of an old text; contents alone cannot tell
        let half = self.half(l, p).filter(|_| !((self.up[l] || !self.crashed[l]) && self.d[l].packs.last().is_some_and(|k| self.d[l].db().chain.contains(&k.0.id) || self.d[l].db().released >= k.0.id)));      // once the batch is recorded, Syncia knows that this swap was refused
        if was == 0 && half.is_none() && !self.oracle.damaged(l, p) { let d = &self.d; let torn = self.torn; let over = &self.over; let _ = self.oracle.missing(l, p, |c| d[0].has(c) || d[1].has(c) || torn || over.contains(&c)); }                   // the person sees that the file is gone
        let gap = c == 0;
        let tag = self.oracle.write(l, p, c, !self.up[l]); if let (true, Some(b)) = (gap, half) { self.oracle.never_was(l, p, b.tag) }
        if gap && self.crashed[l] && !self.up[l] && self.d[l].packs.iter().rev().find_map(|k| k.0.items.iter().find(|i| i.p == p).map(|i| (k.0.id, i))).is_some_and(|(id, i)| i.base == 0 && !i.refused && (self.d[l].get(Name::Ready(id)).is_none() || self.d[l].get(Name::New(id, p)).is_some())) { self.oracle.never_there(l, p) }
        if gap && !self.up[l] && !self.d[l].packs.iter().any(|k| k.0.items.iter().any(|i| i.p == p && i.blob.c == was)) && { let r = &self.d[l].db().rows[p]; r.agreed == Some(0) && r.seen == 0 } { self.oracle.never_there(l, p) }      // came with a restored disk and was deleted before Syncia first looked
        if c == 0 { self.d[l].log(Op::Remove(live)) } else { self.d[l].write(live, Blob { c, tag }) }
        if self.up[l] { let blind = self.has("local"); crate::protocol::noticed(&mut self.d[l], p, blind) }
    }
    /// The program had the file open while Syncia moved it: the save lands wherever the file is now, over the old content.
    fn astray(&mut self, l: usize, p: usize, n: Name) { let Some(old) = self.d[l].get(n) else { return }; let c = self.fresh; self.fresh += 1; let tag = self.oracle.astray(l, p, old.tag, c); self.d[l].write(n, Blob { c, tag }); self.stray.push((l, p, c)); if !self.over.contains(&old.c) { self.over.push(old.c) } }
    /// Such a save must be shown: as the file, or on a card.
    fn told(&mut self) { let d = &self.d; self.stray.retain(|&(l, p, c)| d[l].live(p) != c && !(0..2).any(|x| { let r = &d[x].db().rows[p]; r.card() && r.lost.iter().any(|b| b.c == c) })) }
    pub fn untold_save(&self) -> Option<String> { self.stray.first().map(|(l, p, c)| format!("laptop {l}, path {p}: the save {c} went into a file that Syncia had moved away, and nobody was told")) }
    /// Keeps a first part of the renames and of the commits. 0: none, 1: all, 2: all but the last, 3: half. files 4: only the program ends. files 5: also what was flushed only once is lost. files 6: the folder comes back empty, on one laptop only. db 4: the last flush of the database is lost too.
    pub fn power(&mut self, l: usize, files: u8, db: u8, torn: bool) {
        if files == 4 { let d = &self.d[l]; let open: Vec<usize> = d.packs.iter().filter(|k| !d.db().chain.contains(&k.0.id)).flat_map(|k| k.0.items.iter().map(|i| i.p)).collect(); for p in open { self.oracle.excuse_path(p) } self.up[l] = false; self.dead[l] = true; return }      // only the program was ended: nothing is lost, but a save on top of an unrecorded landing may be asked about
        self.cuts = (self.cuts + 1).min(3); if self.cuts == 3 { self.oracle.third_cut() }      // from the third power cut on only losses count, not unneeded questions
        let bases: Vec<(usize, u8)> = self.d[l].packs.iter().flat_map(|k| k.0.items.iter().filter(|i| i.base != 0).map(|i| (i.p, i.base))).collect(); for (p, b) in bases { self.oracle.same_as_undone(l, p, b) }
        self.torn |= torn; self.note_flushes(); let part = |n: usize, k: u8| match k { 0 => 0, 1 => n, 2 => n.saturating_sub(1), _ => n / 2 };
        let bad: Option<Vec<Blob>> = torn.then(|| { self.flaws = (self.flaws + 1) % 50; let c = GARBAGE + self.flaws; (0..PATHS).map(|p| Blob { c, tag: self.oracle.garbage(l, p, c) }).collect() }); let d = &mut self.d[l]; let mark = std::mem::take(&mut d.mark); if files == 5 { self.at_flush[l].1 = self.before_flush[l].clone() } else { for op in d.log.drain(..mark) { play(&mut d.safe, &op) } } let empty = files == 6 && self.emptied.is_none_or(|x| x == l); if empty { self.emptied = Some(l) } let files = match files { 5 => 0, 6 => 1, x => x }; let all_kept = !torn && part(d.log.len(), files) == d.log.len(); let own: Vec<bool> = (0..PATHS).map(|p| !all_kept && d.log.iter().any(|o| matches!(o, Op::Remove(Name::Live(q)) | Op::Write(Name::Live(q), _) if *q == p))).collect(); let touched: Vec<bool> = (0..PATHS).map(|p| d.log.iter().any(|o| match o { Op::Remove(n) | Op::Write(n, _) => *n == Name::Live(p), Op::Move(a, b) => *a == Name::Live(p) || *b == Name::Live(p) })).collect(); let before: Vec<_> = (0..PATHS).map(|p| d.get(Name::Live(p))).collect(); let names = d.files.clone(); let mut f = d.safe.clone(); let log = d.log[..part(d.log.len(), files)].to_vec();
        for op in &d.log[..part(d.log.len(), files)] { match (op, &bad) { (Op::Write(n, _), Some(b)) => { let (Name::Live(p) | Name::New(_, p) | Name::Out(_, p)) = n else { play(&mut f, op); continue }; f.insert(*n, b[*p]); } _ => play(&mut f, op) } }
        if empty { f.retain(|n, _| !matches!(n, Name::Live(_))) } d.files = f.clone(); d.safe = f; d.log.clear(); let knew: Vec<_> = d.db().rows.iter().map(|r| r.agreed).collect(); let had = d.db().past.clone(); if db == 4 || empty { self.oracle.excuse() } if db == 4 { d.db = vec![d.db_before.clone()] } let n = part(d.db.len() - 1, db); d.db_before = d.db[n].clone(); d.busy = None; d.held = None; d.db = vec![d.db[n].clone()]; d.packs.retain(|p| p.1);
        // It had just been told of a deletion, and the power went before that was on disk: inside this connection only, unless the last flush was lost.
        if self.running || db == 4 { for p in 0..PATHS { if had.iter().any(|x| x.0 == p && !self.d[l].db().past.contains(x)) && self.d[l].live(p) == 0 { self.oracle.forgot(l, p) } } }
        for p in 0..PATHS { if knew[p] == Some(0) && self.d[l].packs.is_empty() && self.d[l].db().rows[p].agreed != knew[p] { self.oracle.excuse_path(p) } }      // the record of a deletion was lost too: a question is fair
        let again = self.crashed[l]; self.up[l] = false; self.crashed[l] = true; self.dead[l] = true; self.d[l].flushes += 1;
        for p in 0..PATHS { if own[p] || self.d[l].db().rows[p].ask { self.oracle.excuse_path(p) } let d = &self.d[l]; if d.get(Name::Live(p)) == before[p] && (before[p].is_some() || all_kept) { self.oracle.unrecorded(l, p); continue } let last = log.iter().rev().find_map(|o| match o { Op::Remove(Name::Live(q)) if *q == p => Some(true), Op::Move(Name::Live(q), _) | Op::Move(_, Name::Live(q)) | Op::Write(Name::Live(q), _) if *q == p => Some(false), _ => None }) ; if last.is_none() && before[p].is_none() && !touched[p] && d.get(Name::Live(p)).is_none() { self.oracle.unrecorded(l, p); continue } let removed = last != Some(false) && self.half(l, p).is_none(); let aside = d.files.iter().filter(|(n, _)| matches!(n, Name::Out(_, q) if *q == p)).map(|x| names.get(x.0).filter(|b| b.c == x.1.c).unwrap_or(x.1).tag).last(); if last.is_none() && touched[p] && (d.get(Name::Live(p)).is_none() || before[p].map(|b| b.c) != d.get(Name::Live(p)).map(|b| b.c)) { if let Some(t) = self.oracle.back(l, p, self.at_flush[l].1[p]) { self.retag(l, p, t) } if let Some(b) = self.half(l, p).filter(|_| self.d[l].live(p) == 0) { self.oracle.never_was(l, p, b.tag) } continue }      // a save is still in the slot, and recovery may put it back once more
            if let Some(t) = self.oracle.power_cut(l, p, d.get(Name::Live(p)).map(|b| b.tag), aside, removed) { self.retag(l, p, t) } }
        // The new file, and the person's deletion of it, were both undone by the cut: the batch looks as if it had never begun.
        if !all_kept { for p in 0..PATHS { let d = &self.d[l]; if before[p].is_none() && d.live(p) == 0 && names.keys().all(|n| !matches!(n, Name::New(_, q) if *q == p)) && d.packs.iter().rev().find_map(|k| k.0.items.iter().find(|i| i.p == p).map(|i| (k.0.id, i))).is_some_and(|(id, i)| i.base == 0 && !i.refused && i.blob.c != 0 && (d.get(Name::New(id, p)).is_some() || d.get(Name::Ready(id)).is_none())) { self.oracle.never_there(l, p) } } }
        // Cut again while recovery had an older version in the slot: that looks just like a person's return to the older text, so Syncia asks. An unneeded question, never a loss.
        if again { for (id, p) in self.d[l].outs() { let d = &self.d[l]; let c = d.get(Name::Out(id, p)).unwrap().c; let base = |k: &Pack| k.items.iter().find(|i| i.p == p).map(|i| i.base); if d.live(p) == 0 && d.packs.iter().any(|k| k.0.id == id && base(&k.0) != Some(c)) && d.packs.iter().any(|k| k.0.id < id && base(&k.0) == Some(c)) { self.oracle.excuse_path(p) } } }
        for p in 0..PATHS { let d = &self.d[l]; if let Some(i) = d.packs.iter().rev().find_map(|k| k.0.items.iter().find(|i| i.p == p)).filter(|i| !i.refused && i.blob.c == d.live(p)) { if i.blob.c == 0 { self.oracle.landed_gone(l, p) } else if let Some(t) = self.oracle.landed(l, p, i.blob.tag) { self.retag(l, p, t) } } }
        if empty { for p in 0..PATHS { if before[p].is_some() { self.flaws = (self.flaws + 1) % 50; self.oracle.vanished(l, p, GARBAGE + self.flaws) } } }
        let d = &self.d; self.stray.retain(|x| x.0 != l || d[l].files.values().any(|b| b.c == x.2)); self.at_flush[l] = (self.d[l].flushes, self.oracle.side[l].now.clone()); self.before_flush[l] = self.at_flush[l].1.clone();
    }
    fn note_flushes(&mut self) { for l in 0..2 { if self.d[l].flushes != self.at_flush[l].0 { let d = &self.d; let torn = self.torn; let over = &self.over; for p in 0..PATHS { if d[l].live(p) == 0 { let _ = self.oracle.missing(l, p, |c| d[0].has(c) || d[1].has(c) || torn || over.contains(&c)); } } self.before_flush[l] = std::mem::take(&mut self.at_flush[l].1); self.at_flush[l] = (self.d[l].flushes, self.oracle.side[l].now.clone()) } } }
    fn look(&mut self) {
        self.note_flushes(); self.told();
        for l in 0..2 { for p in 0..PATHS { if let Some(b) = self.d[l].get(Name::Live(p)) { let d = &self.d; let torn = self.torn; let over = &self.over; let r = self.oracle.sees(l, p, b.tag, |c| d[0].has(c) || d[1].has(c) || torn || over.contains(&c)); self.fail(r) } } }
        for p in 0..PATHS { let card = self.d.iter().any(|d| d.db().rows[p].card()); self.oracle.notice(p, card) }
    }
    /// The laptops compare, and later record, that they show the same.
    pub fn looked(&mut self) { self.look(); self.compared = (self.oracle.count(), (0..PATHS).map(|p| self.oracle.now(p)).collect()) }
/// The receiver recorded that both show the same. The offering laptop 0 only knows it once the answer has arrived.
    pub fn recorded(&mut self, p: usize, id: u32) { let (a, b) = self.compared.1[p]; let was = self.oracle.now(p).0; let knew = self.oracle.knows(); self.oracle.join(p, a, b, self.compared.0); let v = self.oracle.now(p).0; if a != b { self.joins.push((id, self.oracle.now(p).1, self.compared.0)) } if was == a && v != a { self.oracle.unheard(p, a, &knew); self.untold.push((id, p, a, v)) } }
    pub fn answered(&mut self, id: u32) { for (i, p, a, v) in std::mem::take(&mut self.untold) { if i != id { self.untold.push((i, p, a, v)) } else if self.oracle.now(p).0 == a { self.oracle.heard(p, v) } } }
    /// The receiver found the content already there.
    pub fn matched(&mut self, r: usize, p: usize, sent: Tag) { self.look(); if self.d[r].live(p) == 0 { let (a, b) = self.compared.1[p]; let now = self.oracle.now(p); if r == 1 { self.oracle.join(p, a, now.1, self.compared.0) } else { self.oracle.join(p, now.0, b, self.compared.0) } } else { self.oracle.matched(r, p, sent, self.compared.0) } }
    /// Nothing is being swapped on l. A missing file now means a deletion, unless Syncia itself shows the path as undecided.
    pub fn settled(&mut self, l: usize) { self.look(); for p in 0..PATHS { let row = &self.d[l].db().rows[p]; let unsure = row.agreed.is_none() || row.ask || row.card(); if self.d[l].live(p) == 0 && !unsure { let d = &self.d; let torn = self.torn; let over = &self.over; let r = self.oracle.missing(l, p, |c| d[0].has(c) || d[1].has(c) || torn || over.contains(&c)); self.fail(r) } } }
    /// Before every operation of laptop `me`.
    #[track_caller]
    pub fn op(&mut self, me: usize) -> R<()> {
        if self.dead[me] { return Err(Stop) }
        if self.watch { let c = std::panic::Location::caller(); let at = c.line() << 8 ^ c.column(); let step = self.at.wrapping_mul(31) ^ at; self.passed.push(step); self.at = at }
        self.look(); let k = self.ops; self.ops += 1; let now: Vec<Fault> = self.plan.iter().filter(|f| f.0 == k).map(|f| f.1).collect();
        for f in now { if self.watch { let kind = match f { Fault::Cut | Fault::Busy { .. } | Fault::Open { .. } | Fault::Late => 1, Fault::Save { act, .. } => 2 + act as u32, Fault::Power { torn, .. } => 5 + torn as u32 }; let at = self.at; self.passed.push(at.wrapping_mul(131) ^ kind << 28); for t in self.sketch() { self.passed.push((t ^ kind).wrapping_mul(0x9E3779B1) ^ at) } } let before = self.watch.then(|| self.d.clone());
            match f {
            Fault::Busy { l, p } => { if !self.up[l] { self.oracle.excuse_path(p) } self.d[l].busy = Some(p); self.d[l].hold(p); self.interrupted = true }
            Fault::Open { l, p } => { self.oracle.excuse_path(p); self.d[l].hold(p); self.interrupted = true }
            Fault::Late => if let Some(m) = self.wire[1].take() { self.interrupted = true; let _ = crate::protocol::late_message(self, *m); }
            Fault::Cut => { self.cut = true; self.interrupted = true }
            Fault::Save { l, p, act } => { self.interrupted = true; self.save(l, p, act) }
            Fault::Power { l, files, db, torn } => { self.power(l, files, db, torn); self.cut = true; self.interrupted = true; if l == me { self.hit[0] += 1; self.hit[1] += 1; return Err(Stop) } }
            } self.hit[0] += 1; if before.map_or(true, |b| b != self.d) || matches!(f, Fault::Cut | Fault::Busy { .. } | Fault::Open { .. } | Fault::Late) { self.hit[1] += 1 } }
        Ok(())
    }
    /// A message from `me`: fails once the link is gone. The laptop finishes what it is doing until then.
    #[track_caller]
    pub fn send(&mut self, me: usize) -> R<()> { self.op(me)?; if self.cut { Err(Stop) } else { Ok(()) } }

    pub fn wire(&mut self, m: Message) { self.wire[0] = Some(Box::new(m)) }
    pub fn arrived(&mut self) { self.wire[0] = None }

    // ---- events between synchronizations
    pub fn remember(&mut self) { for l in 0..2 { let s = Arc::new((self.image(l), self.oracle.side[l].clone(), self.crashed[l])); if !self.past[l].contains(&s) { self.past[l].push(s) } } }
    fn image(&self, l: usize) -> Disk { let mut d = self.d[l].clone(); d.flush_files(); d.flush_db(); d.flush_packs(); d }
    pub fn images(&self, l: usize) -> usize { self.past[l].len() }
    pub fn restore(&mut self, l: usize, n: usize) { if let Some(s) = self.past[l].get(n).cloned() { self.stray.retain(|x| x.0 != l); self.d[l] = s.0.clone(); self.d[l].settle(); self.oracle.side[l] = s.1.clone(); if l == 1 { let chain = self.d[1].db().chain.clone(); self.untold.retain(|x| chain.contains(&x.0)) } for (id, v, since) in std::mem::take(&mut self.joins) { if self.d.iter().all(|d| d.db().point.is_some_and(|x| x < id)) { self.oracle.unjoin(v, since) } else { self.joins.push((id, v, since)) } } self.up[l] = false; self.crashed[l] = s.2; self.at_flush[l] = (self.d[l].flushes, s.1.now.clone()); self.before_flush[l] = s.1.now.clone(); self.oracle.excuse() } }
    pub fn lose_db(&mut self, l: usize) { self.stray.retain(|x| x.0 != l); for p in 0..PATHS { if self.d[l].live(p) == 0 && (self.cards()[p] || !self.d[l].db().rows[p].lost.is_empty()) { self.oracle.accepts_gone(l, p) } } self.d[l].db = vec![Db::empty(PATHS)]; self.d[l].db_before = Db::empty(PATHS); self.d[l].packs.clear(); self.up[l] = false; self.crashed[l] = false; self.oracle.no_promise(l); self.oracle.excuse() }
    pub fn start(&mut self, plan: Vec<(u32, Fault)>) { for d in &mut self.d { d.busy = None } if let Some(m) = self.wire[0].take() { self.wire[1] = Some(m) } self.plan = plan; self.ops = 0; self.cut = false; self.interrupted = false; self.dead = [false; 2] }
    pub fn retag(&mut self, l: usize, p: usize, tag: Tag) { let d = &mut self.d[l]; let c = d.live(p); for f in [&mut d.files, &mut d.safe] { if let Some(b) = f.get_mut(&Name::Live(p)) { if b.c == c { b.tag = tag } } } for o in &mut d.log { if let Op::Write(n, b) = o { if *n == Name::Live(p) && b.c == c { b.tag = tag } } } }
    /// The state without version numbers and history: per laptop, and per laptop and path, only how things relate to each other.
    pub fn sketch(&self) -> [u32; 2 + 2 * PATHS] {
        let mut out = [0; 2 + 2 * PATHS]; let mut bits = |at: usize, v: &[(u32, u32)]| { let mut x = 0u32; for &(n, of) in v { debug_assert!(n < of); x = x.wrapping_mul(of).wrapping_add(n) } out[at] = x.wrapping_mul(8) + (at as u32 >= 2) as u32 };
        for l in 0..2 { let (d, o) = (&self.d[l], &self.d[1 - l]); let (db, other) = (d.db(), o.db()); let last = d.packs.last();
            let offer = db.offer.as_ref().map_or(0, |x| if Some(x.id) == other.point { 1 } else { 2 });
            bits(l, &[(self.up[l] as u32, 2), (self.crashed[l] as u32, 2), (d.db_dirty() as u32, 2), (!d.log.is_empty() as u32, 2), (match db.point { None => 0, x if x == other.point => 1, Some(x) if other.chain.contains(&x) => 2, _ => 3 }, 4), (db.chain.iter().any(|c| other.chain.contains(c)) as u32, 2), (offer, 3), (d.packs.len().min(2) as u32, 3), (last.map_or(0, |k| 1 + k.1 as u32 + 2 * db.chain.contains(&k.0.id) as u32), 5), (last.is_some_and(|k| d.get(Name::Ready(k.0.id)).is_some()) as u32, 2), (db.past.iter().any(|x| other.past.iter().all(|y| (x.0, x.1) != (y.0, y.1))) as u32, 2)]);
            for p in 0..PATHS { let (r, live, theirs) = (&db.rows[p], d.live(p), o.live(p)); let yes = |b: bool| (b as u32, 2);
                let item = d.packs.iter().rev().find_map(|k| k.0.items.iter().find(|i| i.p == p).map(|i| (k.0.id, i))); let spot = |n: Option<Name>| yes(n.is_some_and(|n| d.get(n).is_some()));
                let offered = db.offer.as_ref().and_then(|x| x.notes.iter().find_map(|n| match n { crate::protocol::Note::Base(q, c) if *q == p => Some(1 + (*c == live) as u32), crate::protocol::Note::Put(i) if i.p == p => Some(3 + (i.blob.c == live) as u32), _ => None })).unwrap_or(0);
                bits(2 + 2 * l + p, &[(if live == 0 { 0 } else if live >= GARBAGE { 1 } else if live == theirs { 2 } else { 3 }, 4), (match r.agreed { None => 0, Some(0) => 1, Some(c) if c == live => 2, _ => 3 }, 4), yes(r.card()), yes(r.ask), yes(!r.lost.is_empty()), yes(r.loses), yes(r.seen == live), yes(d.safe.get(&Name::Live(p)).map_or(0, |b| b.c) == live), yes(db.past.iter().any(|x| x.0 == p && x.1 == live)),
                    (item.map_or(0, |(_, i)| if i.refused { 1 } else if i.blob.c == live { 2 } else if i.base == live { 3 } else { 4 }), 5), spot(item.map(|i| Name::New(i.0, p))), spot(item.map(|i| Name::Out(i.0, p))), (offered, 5)]) }
        }
        out
    }
    pub fn key_same(&self, o: &World) -> bool { self.wrong.is_none() && self.d == o.d && self.oracle == o.oracle && self.up == o.up }
    /// Everything that decides what can happen from here on, for finding states visited before.
    pub fn key(&self) -> impl std::hash::Hash + Eq + '_ { (&self.d, &self.oracle, &self.up, &self.crashed, &self.past, &self.wrong, self.torn, &self.untold, &self.joins, (self.cuts, self.flaws, self.emptied, &self.stray, &self.over, &self.wire)) }
}
