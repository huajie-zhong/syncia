//! Simulated laptops: disk with a write cache, database, network, people who save files at any moment.
//! Every operation of the protocol passes `op`, and there anything may happen.
use crate::oracle::{Oracle, Tag, GARBAGE};
use std::{collections::BTreeMap, sync::Arc};
use syncia_core::{At, Engine, Hash, Id, MemDb, Msg, Note, Pack, PackItem, Path, Res, Row, Seen, Side, Sig, Stop, Version};
use crate::lap::Lap;
pub const PATHS: usize = 2;
/// Path 0 exists on both laptops when they start, path 1 never existed.
pub const START: [u8; PATHS] = [1, 0];
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)] pub struct Blob { pub c: u8, pub tag: Tag, pub n: u32 }      // n: which write it was; the file's signature
impl syncia_core::Body for Blob { fn hash(&self) -> Hash { hash(self.c) } }
pub fn hash(c: u8) -> Hash { let mut h = [0; 32]; h[0] = c; Hash(h) }
/// 0: no file.
pub fn text(v: Version) -> u8 { v.map_or(0, |h| h.0[0]) }
thread_local! { static NAMES: [Path; PATHS] = std::array::from_fn(|p| Path::new(&[b'0' + p as u8])); }
pub fn path(p: usize) -> Path { NAMES.with(|n| n[p].clone()) }
pub fn number(p: &Path) -> usize { (p.bytes()[0] - b'0') as usize }
pub fn live(p: usize) -> At { At::Live(path(p)) }
fn is_live(at: &At, p: usize) -> bool { matches!(at, At::Live(q) if number(q) == p) }
pub const SIDES: [Side; 2] = [Side::Leader, Side::Follower];
#[derive(Clone, PartialEq, Eq, Hash, Debug)] enum Op { Write(At, Blob), Move(At, At), Remove(At) }
type Files = BTreeMap<At, Blob>;
fn play(f: &mut Files, op: &Op) { match op { Op::Write(n, b) => { f.insert(n.clone(), *b); } Op::Move(a, b) => if let Some(x) = f.remove(a) { f.insert(b.clone(), x); }, Op::Remove(n) => { f.remove(n); } } }

/// A file that a program has open, wherever it was moved. `sly`: opened in the very moment of a swap, so the first look does not notice it.
#[derive(Clone, PartialEq, Eq, Hash, Debug)] struct Held { p: usize, at: At, sly: bool }
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Disk { files: Files, safe: Files, log: Vec<Op>, mark: usize, db: Vec<Arc<MemDb>>, db_before: Arc<MemDb>, busy: Option<usize>, held: Option<Held>, packs: Vec<(Arc<Pack<Blob>>, bool)>, slots: Vec<(u64, u32, usize)>, aside: u64, flushes: u32, writes: u32, pub events: Vec<usize>, pub all: bool, /** for the judge: each deletion this laptop knows of, what was deleted, and the checkpoints it had passed before it knew */ pub learned: Vec<(usize, u16, u8, Vec<Id>)> }     // safe: durable whatever happens; log up to mark: flushed once, which NTFS can still lose; db: the first is durable, the last is current; slots: which path each slot of a batch belongs to, for the judge
impl Disk {
    pub fn get(&self, n: &At) -> Option<Blob> { self.files.get(n).copied() }
    /// The records speak of this version.
    pub fn notes(&self, p: usize, c: u8) -> bool { let r = self.row(p); r.seen.is_some_and(|s| text(Some(s.hash)) == c) || r.agreed.is_some_and(|a| text(a) == c) || self.db().past().any(|x| number(&x.path) == p && text(Some(x.hash)) == c) }
    pub fn live(&self, p: usize) -> u8 { self.get(&live(p)).map_or(0, |b| b.c) }
    pub fn seen(&self, n: &At) -> Option<Seen> { self.get(n).map(|b| Seen { sig: Some(sig(b)), hash: hash(b.c) }) }
    pub fn remove(&mut self, n: &At) { self.log(Op::Remove(n.clone())) }
    fn log(&mut self, op: Op) {
        if let Some(h) = &mut self.held { match &op { Op::Move(a, b) if *a == h.at => h.at = b.clone(), Op::Remove(a) if *a == h.at => self.held = None, _ => {} } }
        for p in 0..PATHS { if match &op { Op::Write(a, _) | Op::Remove(a) => is_live(a, p), Op::Move(a, b) => is_live(a, p) || is_live(b, p) } && !self.events.contains(&p) { self.events.push(p); self.events.sort() } }
        play(&mut self.files, &op); self.log.push(op)
    }
    /// A program has the file open: Windows refuses to open it alone, Linux refuses a lease (measured, tools/inuse).
    pub fn in_use(&mut self, n: &At) -> bool { match &mut self.held { Some(h) if h.at == *n => !std::mem::take(&mut h.sly) || matches!(n, At::Kept(_)), _ => false } }
    fn hold(&mut self, p: usize, sly: bool) { self.held = self.files.contains_key(&live(p)).then_some(Held { p, at: live(p), sly }) }
    pub fn held(&self, p: usize) -> bool { self.held.as_ref().is_some_and(|h| h.p == p) }
    pub fn close(&mut self) { self.held = None }
    pub fn write(&mut self, n: &At, b: Blob) { self.writes += 1; self.log(Op::Write(n.clone(), Blob { n: self.writes, ..b })) }
    /// Another program had the file open before (until the synchronization ends). Half of these programs do not even allow a rename.
    pub fn stiff(&self, n: &At) -> bool { self.busy.is_some_and(|p| is_live(n, p)) && self.writes % 2 == 0 }
    /// Where a new file should come, something else is in the way. The old one can go back: rights that allow taking out but not putting in are too rare to plan for.
    pub fn blocked(&self, n: &At) -> bool { self.busy.is_some_and(|p| is_live(n, p)) && !self.files.contains_key(n) && self.writes % 2 == 1 }
    /// `replace` false: only if the target is free.
    pub fn rename(&mut self, a: &At, b: &At, replace: bool) -> Option<Sig> { if !replace && self.files.contains_key(b) { return None } let x = self.get(a)?; self.log(Op::Move(a.clone(), b.clone())); Some(sig(x)) }
    pub fn put_aside(&mut self, n: &At) -> Option<At> { self.get(n)?; while self.files.contains_key(&At::Kept(self.aside)) || self.safe.contains_key(&At::Kept(self.aside)) { self.aside += 1 } let to = At::Kept(self.aside); self.log(Op::Move(n.clone(), to.clone())); Some(to) }
    pub fn leftovers(&self) -> Vec<At> { self.files.keys().filter(|n| !matches!(n, At::Live(_) | At::Kept(_))).cloned().collect() }
    /// The old files that Syncia took out, with their path.
    fn outs(&self) -> Vec<(At, usize)> { self.slots.iter().map(|&(no, i, p)| (At::Old(no, i), p)).filter(|x| self.files.contains_key(&x.0)).collect() }
    pub fn ready_paths(&self, no: u64) -> Vec<Path> { match self.get(&At::Ready(no)) { Some(b) if b.c == 1 => self.slots.iter().filter(|s| s.0 == no).map(|s| path(s.2)).collect(), _ => vec![] } }
    /// The old file was taken out, and the list that says where it belongs is damaged: without records nobody can know. It goes to history.
    fn nameless(&self, p: usize) -> bool { self.outs().iter().any(|(at, q)| *q == p && matches!(at, At::Old(no, _) if self.ready_paths(*no).is_empty())) }
    /// The newest batch with this path.
    fn item(&self, p: usize) -> Option<(u64, u32, &PackItem<Blob>)> { let path = path(p); self.packs.iter().rev().find_map(|k| k.0.items.iter().position(|i| i.path == path).map(|i| (k.0.no, i as u32, &k.0.items[i]))) }
    fn unfinished(&self) -> Option<&Pack<Blob>> { self.packs.last().map(|k| &*k.0).filter(|k| k.no > self.db().head.released && !self.db().points().any(|x| x == k.id)) }
    /// Windows confirms this, yet a cut that tears a later write to the journal can take it back. Only the next flush makes it sure (measured, tools/powercut).
    pub fn flush_files(&mut self) { for op in self.log.drain(..self.mark) { play(&mut self.safe, &op) } self.mark = self.log.len(); self.flushes += 1; let (f, s) = (&self.files, &self.safe); self.slots.retain(|&(no, ..)| f.contains_key(&At::Ready(no)) || s.contains_key(&At::Ready(no)) || f.keys().chain(s.keys()).any(|n| matches!(n, At::Old(k, _) if *k == no)) || self.packs.iter().any(|k| k.0.no == no) || !self.log.is_empty()) }
    /// A flush after which everything flushed before it is safe from that.
    pub fn harden(&mut self) { self.flush_files(); self.db_before = self.db[0].clone() }
    /// A disk image is on the disk as a whole.
    fn settle(&mut self) { self.safe = self.files.clone(); self.log.clear(); self.mark = 0; self.flush_db(); self.db_before = self.db[0].clone(); self.flush_packs(); self.busy = None; self.held = None }
    pub fn db_dirty(&self) -> bool { self.db.len() > 1 }
    pub fn db(&self) -> &MemDb { self.db.last().unwrap() }
    pub fn carded(&self, p: usize) -> bool { NAMES.with(|n| self.db().get(&n[p]).is_some_and(|r| r.card.is_some())) }
    pub fn row(&self, p: usize) -> Row { self.db().row(&path(p)) }
    pub fn commit(&mut self, change: syncia_core::Change) { let mut d = self.db().clone(); d.apply(change); self.db.push(Arc::new(d)) }
    pub fn flush_db(&mut self) { let d = self.db.pop().unwrap(); self.db.truncate(1); self.db_before = self.db.pop().unwrap_or(d.clone()); self.db = vec![d] }
    /// Every batch whose space was not given back.
    pub fn packs(&self) -> Vec<u64> { self.packs.iter().map(|p| p.0.no).collect() }
    pub fn pack(&self, no: u64) -> Option<Pack<Blob>> { self.packs.iter().find(|p| p.0.no == no).map(|p| (*p.0).clone()) }
    pub fn add_pack(&mut self, k: Pack<Blob>) { for (i, x) in k.items.iter().enumerate() { self.slots.push((k.no, i as u32, number(&x.path))) } self.packs.push((Arc::new(k), false)) }
    pub fn flush_packs(&mut self) { self.packs.iter_mut().for_each(|p| p.1 = true) }
    pub fn drop_packs(&mut self, no: u64) { self.packs.retain(|p| p.0.no > no) }
    pub fn kept(&self, c: u8) -> bool { self.files.iter().any(|(n, b)| matches!(n, At::Kept(_)) && b.c == c) }
    fn has(&self, c: u8) -> bool { self.files.values().any(|b| b.c == c) || self.packs.iter().any(|p| p.0.items.iter().any(|i| text(i.version()) == c)) }
}
fn sig(b: Blob) -> Sig { Sig { size: 1, modified: b.n as i64, changed: b.n as i64, file: 0 } }

/// What can happen inside a synchronization, just before its k-th operation.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)] pub enum Fault { Cut, Busy { l: usize, p: usize }, Open { l: usize, p: usize }, Late, Power { l: usize, files: u8, db: u8, torn: bool }, Save { l: usize, p: usize, act: Act } }
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)] pub enum Act { New, First, Delete, Same }      // Same: a program saves into the file that it had opened, and closes it

#[derive(Clone, Debug)]
pub struct World {
    pub d: [Disk; 2], pub oracle: Oracle, pub engine: [Option<Engine>; 2], pub up: [bool; 2], pub crashed: [bool; 2], pub next: u32, pub wrong: Option<String>, pub bug: &'static str,
    torn: bool, fresh: u8, past: [Vec<Arc<(Disk, crate::oracle::Side, bool)>>; 2], pub ops: u32, plan: Vec<(u32, Fault)>, cut: bool, pub interrupted: bool, /** one of them may have forgotten what the other counts as told */ pub pruned: bool, dead: [bool; 2], viewed: [Vec<(u16, usize)>; 2], compared: [Vec<(u16, usize)>; 2], untold: Vec<(u32, usize, u16, u16)>, joins: Vec<(u32, u16, usize)>, cuts: u8, flaws: u8, emptied: Option<usize>, stray: Vec<(usize, usize, u8)>, over: Vec<u8>, wire: [Option<Box<(usize, u64, Msg<Blob>)>>; 2], late: Option<Box<(usize, u64, Msg<Blob>)>>, session: u64, sent: Option<Box<(usize, Id, Vec<usize>, Vec<(usize, Option<Tag>)>)>>, pub running: bool, at_flush: [(u32, Vec<u16>); 2], before_flush: [Vec<u16>; 2],
    /// Only for the guided searches: which places were passed, and which faults hit. Never part of the state.
    pub steps: u32, pub trace: bool, pub watch: bool, pub passed: Vec<u32>, at: u32, pub hit: [u32; 2],
    /// Writes every commit down for the proof.
    pub follow: Option<Box<crate::follow::Follow>>,
}
impl World {
    pub fn new(bug: &'static str) -> Self {
        let (mut oracle, tags) = Oracle::new(&START); oracle.spare = bug.split('+').any(|b| b == "spare"); let files: Files = tags.iter().enumerate().filter(|x| START[x.0] != 0).map(|(p, &tag)| (live(p), Blob { c: 1, tag, n: 0 })).collect();
        let mut db = MemDb::default(); for p in 0..PATHS { if START[p] != 0 { let seen = files.get(&live(p)).map(|b| Seen { sig: Some(sig(*b)), hash: hash(b.c) }); let mut c = syncia_core::Change::default(); c.rows.insert(path(p), Row { seen, agreed: Some(Some(hash(START[p]))), ..Row::default() }); db.apply(c) } }
        db.apply(syncia_core::Change { log: vec![syncia_core::LogOp::Pass(Id(0))], head: syncia_core::Head { point: Some(Id(0)), ..Default::default() }, ..Default::default() });
        let first = oracle.side[0].now.clone(); let d = Disk { safe: files.clone(), files, log: vec![], mark: 0, db: vec![Arc::new(db.clone())], db_before: Arc::new(db), busy: None, held: None, packs: vec![], slots: vec![], aside: 0, flushes: 0, writes: 0, events: vec![], all: false, learned: vec![] };
        let viewed: Vec<(u16, usize)> = first.iter().map(|&v| (v, PATHS)).collect();
        World { d: [d.clone(), d], oracle, engine: SIDES.map(|s| Some(Engine::new(s))), up: [true; 2], crashed: [false; 2], next: 1, wrong: None, bug, torn: false, fresh: 2, past: [vec![], vec![]], ops: 0, plan: vec![], cut: false, interrupted: false, pruned: false, dead: [false; 2], viewed: [viewed.clone(), viewed.clone()], compared: [viewed.clone(), viewed], untold: vec![], joins: vec![], cuts: 0, flaws: 0, emptied: None, stray: vec![], over: vec![], wire: [None, None], late: None, session: 0, sent: None, running: false, before_flush: [first.clone(), first.clone()], at_flush: [(0, first.clone()), (0, first)], steps: 0, trace: false, watch: false, passed: vec![], at: 0, hit: [0; 2], follow: None }
    }
    pub fn has(&self, bug: &str) -> bool { !self.bug.is_empty() && self.bug.split('+').any(|b| b == bug) }
    pub fn id(&mut self) -> Id { self.next += 1; Id(self.next as u128 - 1) }
    pub fn fail(&mut self, r: Result<(), String>) { if let Err(e) = r { self.wrong.get_or_insert(e); } }
    /// A swap was interrupted between "old one out" and "new one in": the old file.
    fn half(&self, l: usize, p: usize) -> Option<Blob> { let d = &self.d[l]; let (no, i, x) = d.item(p).filter(|x| !x.2.refused)?; let out = d.get(&At::Old(no, i)); if x.new.is_some() { out.filter(|_| d.get(&At::New(no, i)).is_some()) } else { out.filter(|b| b.c != text(x.base)) } }
    /// The batch with this path had not begun, or its new file was not moved yet.
    fn unmoved(&self, l: usize, p: usize) -> bool { let d = &self.d[l]; d.item(p).is_some_and(|(no, i, x)| x.base.is_none() && !x.refused && (d.get(&At::Ready(no)).is_none() || d.get(&At::New(no, i)).is_some())) }
    pub fn save(&mut self, l: usize, p: usize, act: Act) {
        self.note_flushes();
        let was = self.d[l].live(p);
        if act == Act::Same { let held = self.d[l].held.take(); if let Some(h) = held { if h.at != live(h.p) { self.astray(l, h.p, h.at); return } return self.save(l, h.p, Act::New) } }
        let c = match act { Act::New | Act::Same => { self.fresh += 1; self.fresh - 1 } Act::First => 1, Act::Delete => 0 };
        if c == was || !self.up[l] && act == Act::First { return }                                         // the program would see by the file's times that this is a new save of an old text; contents alone cannot tell
        let half = self.half(l, p).filter(|_| !((self.up[l] || !self.crashed[l]) && self.d[l].unfinished().is_none()));      // once the batch is recorded, Syncia knows that this swap was refused
        if was == 0 && half.is_none() && !self.oracle.damaged(l, p) { let d = &self.d; let torn = self.torn; let over = &self.over; let _ = self.oracle.missing(l, p, |c| d[0].has(c) || d[1].has(c) || torn || over.contains(&c)); }                   // the person sees that the file is gone
        if was == 0 && self.d[l].held.as_ref().is_some_and(|h| h.p == p && h.at != live(p)) { self.oracle.excuse_path(p) }      // a file that is in use had just been taken out and cannot go back now: the person has seen neither state for longer than that moment
        let gap = c == 0;
        // deleted before Syncia had recorded the file: nobody can know
        let known = { let r = self.d[l].row(p); r.seen.is_some_and(|s| text(Some(s.hash)) == was) || r.card.is_none() && r.agreed.is_some_and(|a| text(a) == was) };     // with a question open, a missing file is what the question was about
        let tag = self.oracle.write(l, p, c, !self.up[l]); if gap && !known { self.oracle.side[l].deleted[p].pop(); } if let (true, Some(b)) = (gap, half) { self.oracle.never_was(l, p, b.tag) }
        if gap && self.crashed[l] && !self.up[l] && self.unmoved(l, p) { self.oracle.never_there(l, p) }
        // The damaged new file is still aside: the power went once more while it was being replaced. The disk looks the same if the good one was not in place yet.
        if gap && self.crashed[l] && !self.up[l] { let d = &self.d[l]; let base = d.item(p).filter(|(no, i, _)| d.get(&At::Old(*no, i + d.packs.last().unwrap().0.items.len() as u32)).is_some()).map(|(no, i, _)| d.get(&At::Old(no, i)));
            if let Some(b) = base { if let Some(b) = b { self.oracle.never_was(l, p, b.tag) } else { self.oracle.never_there(l, p) } } }
        if gap && !self.up[l] && !self.d[l].packs.iter().any(|k| k.0.items.iter().any(|i| number(&i.path) == p && text(i.version()) == was)) && { let r = self.d[l].row(p); r.agreed == Some(None) && r.seen.is_none() } { self.oracle.never_there(l, p) }      // came with a restored disk and was deleted before Syncia first looked
        if c == 0 { self.d[l].remove(&live(p)) } else { self.d[l].write(&live(p), Blob { c, tag, n: 0 }) }
        if self.up[l] && !self.running { self.with(l, |e, lap| e.notice(lap)); }
    }
    /// The program had the file open while Syncia moved it: the save lands wherever the file is now, over the old content.
    fn astray(&mut self, l: usize, p: usize, n: At) { let Some(old) = self.d[l].get(&n) else { return }; let c = self.fresh; self.fresh += 1; let tag = self.oracle.astray(l, p, old.tag, c); self.d[l].write(&n, Blob { c, tag, n: 0 }); self.stray.push((l, p, c)); if !self.over.contains(&old.c) { self.over.push(old.c) } }
    /// Such a save must be shown: as the file, or on a card.
    fn told(&mut self) { let d = &self.d; self.stray.retain(|&(l, p, c)| d[l].live(p) != c && !(0..2).any(|x| { let r = d[x].row(p); r.card.is_some() && r.lost.contains(&hash(c)) })) }
    pub fn untold_save(&self) -> Option<String> { self.stray.first().map(|(l, p, c)| format!("laptop {l}, path {p}: the save {c} went into a file that Syncia had moved away, and nobody was told")) }
    /// Keeps a first part of the renames and of the commits. 0: none, 1: all, 2: all but the last, 3: half. files 4: only the program ends. files 5: also what was flushed only once is lost. files 6: the folder comes back empty, on one laptop only. db 4: the last flush of the database is lost too.
    pub fn power(&mut self, l: usize, files: u8, db: u8, torn: bool) {
        if files == 4 { let d = &self.d[l]; let open: Vec<usize> = d.packs.iter().filter(|k| !d.db().points().any(|x| x == k.0.id)).flat_map(|k| k.0.items.iter().map(|i| number(&i.path))).collect(); for p in open { self.oracle.excuse_path(p) } self.up[l] = false; self.dead[l] = true; return }      // only the program was ended: nothing is lost, but a save on top of an unrecorded landing may be asked about
        self.cuts = (self.cuts + 1).min(3); if self.cuts == 3 { self.oracle.third_cut() }      // from the third power cut on only losses count, not unneeded questions
        let bases: Vec<(usize, u8)> = self.d[l].packs.iter().flat_map(|k| k.0.items.iter().filter(|i| i.base.is_some()).map(|i| (number(&i.path), text(i.base)))).collect(); for (p, b) in bases { self.oracle.same_as_undone(l, p, b) }
        self.torn |= torn; self.note_flushes(); let part = |n: usize, k: u8| match k { 0 => 0, 1 => n, 2 => n.saturating_sub(1), _ => n / 2 };
        let bad: Option<Vec<Blob>> = torn.then(|| { self.flaws = (self.flaws + 1) % 50; let c = GARBAGE + self.flaws; (0..PATHS).map(|p| Blob { c, tag: self.oracle.garbage(l, p, c), n: 0 }).collect() }); let d = &mut self.d[l]; let mark = std::mem::take(&mut d.mark); if files == 5 { self.at_flush[l].1 = self.before_flush[l].clone() } else { for op in d.log.drain(..mark) { play(&mut d.safe, &op) } } let empty = files == 6 && self.emptied.is_none_or(|x| x == l); if empty { self.emptied = Some(l) } if files == 5 && self.emptied == Some(1 - l) { (0..PATHS).for_each(|p| self.oracle.no_promise_for(l, p)) } /* this disk lost what it had said is safe, and the other one everything */ let files = match files { 5 => 0, 6 => 1, x => x }; let all_kept = !torn && part(d.log.len(), files) == d.log.len(); let own: Vec<bool> = (0..PATHS).map(|p| !all_kept && d.log.iter().any(|o| matches!(o, Op::Remove(q) | Op::Write(q, _) if is_live(q, p)))).collect(); let touched: Vec<bool> = (0..PATHS).map(|p| d.log.iter().any(|o| match o { Op::Remove(n) | Op::Write(n, _) => is_live(n, p), Op::Move(a, b) => is_live(a, p) || is_live(b, p) })).collect(); let before: Vec<_> = (0..PATHS).map(|p| d.get(&live(p))).collect(); let names = d.files.clone(); let mut f = d.safe.clone(); let log = d.log[..part(d.log.len(), files)].to_vec();
        for op in &d.log[..part(d.log.len(), files)] { match (op, &bad) { (Op::Write(n, x), Some(b)) => { let p = match n { At::Live(q) => number(q), At::New(no, i) | At::Old(no, i) => d.slots.iter().find(|s| (s.0, s.1) == (*no, *i)).map_or(0, |s| s.2), At::Ready(_) => 0, At::Kept(_) => { play(&mut f, op); continue } }; f.insert(n.clone(), Blob { n: x.n, ..b[p] }); } _ => play(&mut f, op) } }
        if empty { f.retain(|n, _| !matches!(n, At::Live(_))) } d.files = f.clone(); d.safe = f; d.log.clear(); let knew: Vec<_> = (0..PATHS).map(|p| d.row(p).agreed).collect(); let answers: Vec<_> = (0..PATHS).map(|p| d.row(p).choice).collect(); let had: Vec<_> = d.db().past().cloned().collect(); if db == 4 || empty { self.oracle.excuse() } if db == 4 { d.db = vec![d.db_before.clone()] } let n = part(d.db.len() - 1, db); d.db_before = d.db[n].clone(); d.busy = None; d.held = None; d.db = vec![d.db[n].clone()]; d.packs.retain(|p| p.1); d.events.clear();
        for p in 0..PATHS { if let (Some(k), None) = (answers[p], self.d[l].row(p).choice) { self.oracle.unanswered(if k == syncia_core::Keep::Mine { l } else { 1 - l }, p) } }
        // It had just been told of a deletion, and the power went before that was on disk: inside this connection only, unless the last flush was lost.
        if self.running || db == 4 { for p in 0..PATHS { if had.iter().any(|x| number(&x.path) == p && !self.d[l].db().had(&x.path, &x.hash)) && self.d[l].live(p) == 0 { self.oracle.forgot(l, p) } } }
        for p in 0..PATHS { if knew[p] == Some(None) && self.d[l].unfinished().is_none() && self.d[l].row(p).agreed != knew[p] { self.oracle.excuse_path(p) } }      // the record of a deletion was lost too: a question is fair
        let again = self.crashed[l]; self.up[l] = false; self.crashed[l] = true; self.dead[l] = true; self.d[l].flushes += 1;
        for p in 0..PATHS { if own[p] || self.d[l].row(p).doubt { self.oracle.excuse_path(p) } let d = &self.d[l]; if d.get(&live(p)) == before[p] && (before[p].is_some() || all_kept) { self.oracle.unrecorded(l, p); continue } let last = log.iter().rev().find_map(|o| match o { Op::Remove(q) if is_live(q, p) => Some(true), Op::Move(q, _) | Op::Move(_, q) | Op::Write(q, _) if is_live(q, p) => Some(false), _ => None }) ; if last.is_none() && before[p].is_none() && !touched[p] && d.get(&live(p)).is_none() { self.oracle.unrecorded(l, p); continue } let removed = last != Some(false) && self.half(l, p).is_none(); let aside = d.outs().into_iter().filter(|x| x.1 == p).map(|x| { let now = d.get(&x.0).unwrap(); names.get(&x.0).copied().filter(|b| b.c == now.c).unwrap_or(now).tag }).last(); if last.is_none() && touched[p] && (d.get(&live(p)).is_none() || before[p].map(|b| b.c) != d.get(&live(p)).map(|b| b.c)) { if let Some(t) = self.oracle.back(l, p, self.at_flush[l].1[p]) { self.retag(l, p, t) } if let Some(b) = self.half(l, p).filter(|_| self.d[l].live(p) == 0) { self.oracle.never_was(l, p, b.tag) } continue }      // a save is still in the slot, and recovery may put it back once more
            if let Some(t) = self.oracle.power_cut(l, p, d.get(&live(p)).map(|b| b.tag), aside, removed) { self.retag(l, p, t) } }
        // The new file, and the person's deletion of it, were both undone by the cut: the batch looks as if it had never begun.
        if !all_kept { for p in 0..PATHS { let gone = names.keys().all(|n| !matches!(n, At::New(no, i) if self.d[l].slots.contains(&(*no, *i, p)))); if before[p].is_none() && self.d[l].live(p) == 0 && gone && self.unmoved(l, p) && self.d[l].item(p).is_some_and(|x| x.2.new.is_some()) { self.oracle.never_there(l, p) } } }
        // Cut again while recovery had an older version in the slot: that looks just like a person's return to the older text, so Syncia asks. An unneeded question, never a loss.
        if again { for (at, p) in self.d[l].outs() { let d = &self.d[l]; let c = d.get(&at).unwrap().c; let At::Old(no, _) = at else { continue }; let base = |k: &Pack<Blob>| k.items.iter().find(|i| number(&i.path) == p).map(|i| text(i.base)); if d.live(p) == 0 && d.packs.iter().any(|k| k.0.no == no && base(&k.0) != Some(c)) && d.packs.iter().any(|k| k.0.no < no && base(&k.0) == Some(c)) { self.oracle.excuse_path(p) } } }
        for p in 0..PATHS { let d = &self.d[l]; if let Some(new) = d.item(p).filter(|i| !i.2.refused && text(i.2.version()) == d.live(p)).map(|i| i.2.new) { match new { None => self.oracle.landed_gone(l, p), Some(b) => if let Some(t) = self.oracle.landed(l, p, b.tag) { self.retag(l, p, t) } } } }
        if empty { for p in 0..PATHS { if before[p].is_some() { self.flaws = (self.flaws + 1) % 50; self.oracle.vanished(l, p, GARBAGE + self.flaws) } } }
        let d = &self.d; self.stray.retain(|x| x.0 != l || d[l].files.values().any(|b| b.c == x.2)); self.at_flush[l] = (self.d[l].flushes, self.oracle.side[l].now.clone()); self.before_flush[l] = self.at_flush[l].1.clone(); let d = &self.d[l]; for p in 0..PATHS { if !d.row(p).agreed.is_some_and(|a| text(a) == d.live(p)) { self.oracle.not_agreed(l, p) } }
        let d = &self.d[l]; self.oracle.after_cut(l, |p, c| d.notes(p, c));
    }
    fn note_flushes(&mut self) { for l in 0..2 { if self.d[l].flushes != self.at_flush[l].0 { let d = &self.d; let torn = self.torn; let over = &self.over; for p in 0..PATHS { if d[l].live(p) == 0 { let _ = self.oracle.missing(l, p, |c| d[0].has(c) || d[1].has(c) || torn || over.contains(&c)); } } self.before_flush[l] = std::mem::take(&mut self.at_flush[l].1); self.at_flush[l] = (self.d[l].flushes, self.oracle.side[l].now.clone()) } } }
    fn look(&mut self) {
        self.note_flushes(); self.told();
        for l in 0..2 { for p in 0..PATHS { if let Some(b) = self.d[l].get(&live(p)) { let d = &self.d; let torn = self.torn; let over = &self.over; let r = self.oracle.sees(l, p, b.tag, |c| d[0].has(c) || d[1].has(c) || torn || over.contains(&c)); self.fail(r) } } }
        for p in 0..PATHS { let card = self.d.iter().any(|d| d.carded(p)); self.oracle.notice(p, card) }
    }
    /// Laptop l has just looked at its file: this is what it knows of it from now on.
    pub fn view(&mut self, l: usize, p: usize) { self.look(); self.viewed[l][p] = (self.oracle.side[l].now[p], self.oracle.count()) }
    fn join(&mut self, p: usize, a: u16, b: u16) -> usize { let since = [0, 1].map(|l| self.compared[l][p].1); self.oracle.join(p, a, b, since); since[0].min(since[1]) }
    /// The receiver recorded that both show the same. The offering laptop 0 only knows it once the answer has arrived.
    pub fn recorded(&mut self, p: usize, id: u32) { let (a, b) = (self.compared[0][p].0, self.compared[1][p].0); let was = self.oracle.now(p).0; let knew = self.oracle.knows(); let since = self.join(p, a, b); let v = self.oracle.now(p).0; if a != b { self.joins.push((id, self.oracle.now(p).1, since)) } if was == a && v != a { self.oracle.unheard(p, a, &knew); self.untold.push((id, p, a, v)) } }
    pub fn answered(&mut self, id: u32) { for (i, p, a, v) in std::mem::take(&mut self.untold) { if i != id { self.untold.push((i, p, a, v)) } else if self.oracle.now(p).0 == a { self.oracle.heard(p, v) } } }
    /// The receiver found the content already there.
    pub fn matched(&mut self, r: usize, p: usize) { self.look(); let since = [0, 1].map(|l| self.compared[l][p].1); if self.d[r].live(p) == 0 { let now = self.oracle.now(p); if r == 1 { self.join(p, self.compared[0][p].0, now.1); } else { self.join(p, now.0, self.compared[1][p].0); } } else if let Some(b) = self.d[r].item(p).and_then(|x| x.2.new) { self.oracle.matched(r, p, b.tag, since) } }
    /// Nothing is being swapped on l. A missing file now means a deletion, unless Syncia itself shows the path as undecided.
    pub fn settled(&mut self, l: usize) { self.look(); for p in 0..PATHS { let row = self.d[l].row(p); let unsure = self.d[l].db().head.point.is_none() || row.agreed.is_none() || row.doubt || row.card.is_some() || !row.lost.is_empty(); if self.d[l].live(p) == 0 && !unsure { let d = &self.d; let torn = self.torn; let over = &self.over; let r = self.oracle.missing(l, p, |c| d[0].has(c) || d[1].has(c) || torn || over.contains(&c)); self.fail(r) } } }
    /// Before every operation of laptop `me`.
    #[track_caller]
    pub fn op(&mut self, me: usize) -> Res<()> {
        if self.dead[me] { return Err(Stop) }
        if self.trace { let c = std::panic::Location::caller(); println!("      @{} laptop {me} {}:{}", self.ops, c.file().rsplit('/').next().unwrap(), c.line()) }
        if self.watch { let c = std::panic::Location::caller(); let at = c.line() << 8 ^ c.column(); let step = self.at.wrapping_mul(31) ^ at; self.passed.push(step); self.at = at }
        self.look(); let k = self.ops; self.ops += 1; let now: Vec<Fault> = self.plan.iter().filter(|f| f.0 == k).map(|f| f.1).collect();
        for f in now { if self.watch { let kind = match f { Fault::Cut | Fault::Busy { .. } | Fault::Open { .. } | Fault::Late => 1, Fault::Save { act, .. } => 2 + act as u32, Fault::Power { torn, .. } => 5 + torn as u32 }; let at = self.at; self.passed.push(at.wrapping_mul(131) ^ kind << 28); for t in self.sketch() { self.passed.push((t ^ kind).wrapping_mul(0x9E3779B1) ^ at) } } let before = self.watch.then(|| self.d.clone());
            match f {
            Fault::Busy { l, p } => { if !self.up[l] { self.oracle.excuse_path(p) } self.d[l].busy = Some(p); self.d[l].hold(p, false); self.interrupted = true }
            Fault::Open { l, p } => { self.oracle.excuse_path(p); self.d[l].hold(p, true); self.interrupted = true }
            Fault::Late => if let Some(m) = self.wire[1].take() { self.interrupted = true; self.late = Some(m) }      // it is read once this laptop has time for it
            Fault::Cut => { self.cut = true; self.interrupted = true }
            Fault::Save { l, p, act } => { self.interrupted = true; self.save(l, p, act) }
            Fault::Power { l, files, db, torn } => { self.power(l, files, db, torn); self.cut = true; self.interrupted = true; if l == me { self.hit[0] += 1; self.hit[1] += 1; return Err(Stop) } }
            } self.hit[0] += 1; if before.map_or(true, |b| b != self.d) || matches!(f, Fault::Cut | Fault::Busy { .. } | Fault::Open { .. } | Fault::Late) { self.hit[1] += 1 } }
        Ok(())
    }
    /// A message from `me`: fails once the link is gone. The laptop finishes what it is doing until then.
    #[track_caller]
    pub fn send(&mut self, me: usize) -> Res<()> { self.op(me)?; if self.cut { Err(Stop) } else { Ok(()) } }

    /// Runs one laptop until it has nothing more to do. None: it lost power meanwhile.
    pub fn with<T>(&mut self, l: usize, f: impl FnOnce(&mut Engine, &mut Lap) -> Res<T>) -> Option<T> {
        syncia_core::plant(self.bug); if !self.up[l] { self.engine[l] = None } let mut e = self.engine[l].take()?; let r = f(&mut e, &mut Lap { w: self, l }); if self.up[l] { self.engine[l] = Some(e) } r.ok()
    }
    fn boot(&mut self, l: usize) -> Option<()> { syncia_core::plant(self.bug); self.d[l].all = true; self.engine[l] = None; let e = Engine::start(&mut Lap { w: self, l }, SIDES[l]).ok()?; self.engine[l] = Some(e); self.up[l] = true; self.crashed[l] = false; self.settled(l); Some(()) }
    /// One round, from the start of both programs if necessary, until both are idle. None: something ended it.
    pub fn round(&mut self) -> Option<()> {
        for l in 0..2 { if !self.up[l] { self.boot(l)? } } if self.wire[1].is_some() || self.late.is_some() { self.session += 1 } let session = self.session; let mut todo = std::collections::VecDeque::new();
        for l in 0..2 { for m in self.with(l, |e, lap| e.begin(lap, session))? { todo.push_back((1 - l, m)) } }
        while let Some((to, m)) = todo.pop_front() {
            self.wire[0] = Some(Box::new((to, session, m.clone()))); self.send(1 - to).ok()?; self.wire[0] = None;
            if let Some(m) = self.late.take() { let (to, old, m) = *m; self.with(to, |e, lap| e.receive_msg(lap, old, m))?; }
            match &m {
                Msg::Status(_) => { self.compared[1] = self.viewed[1].clone(); if let Some(f) = &mut self.follow { f.status(1, self.d[1].db()) } }
                Msg::Offer(b) => { let s = 1 - to; self.compared[s] = self.viewed[s].clone(); self.sent = Some(Box::new((s, b.offer.id, b.offer.notes.iter().filter_map(|n| if let Note::Same { path, .. } = n { Some(number(path)) } else { None }).collect(), b.items.iter().map(|i| (number(&i.path), i.new.map(|b| b.tag))).collect()))) }
                _ => {}
            }
            if self.trace { println!("      to {to}: {m:?}") }
            let answer = if let Msg::Answer(a) = &m { Some(a.clone()) } else { None };
            for m in self.with(to, |e, lap| e.receive_msg(lap, session, m))? { todo.push_back((1 - to, m)) }
            if let (Some(a), Some(x)) = (answer, self.sent.clone()) { if x.1 == a.id && x.0 == to { for (p, got) in a.got { let p = number(&p); if let (syncia_core::Got::Landed, Some(Some(tag))) = (got, x.3.iter().find(|i| i.0 == p).map(|i| i.1)) { self.oracle.promise(1 - to, p, tag) } } } }
        }
        let long = self.next % 2 == 0; for l in 0..2 { self.with(l, |e, lap| if long { e.tidy(lap) } else { e.checkpoint(lap) })?; } self.send(0).ok()      // half of the time nothing follows for a while
    }
    /// A person answers a card on laptop l: the version on laptop x stays.
    pub fn choose(&mut self, p: usize, x: usize) -> bool {
        let rows = [0, 1].map(|l| self.d[l].row(p)); let l = (self.fresh as usize + p) % 2; let (a, b) = (self.d[0].db().head.point, self.d[1].db().head.point);
        if self.up != [true; 2] || a.is_none() || a != b || !(0..2).all(|l| rows[l].card.is_some_and(|c| text(c) == self.d[1 - l].live(p)) ) || rows[l].choice.is_some() { return false }
        self.with(l, |e, lap| e.choose(lap, &path(p), if x == l { syncia_core::Keep::Mine } else { syncia_core::Keep::Theirs })) == Some(true)
    }
    pub fn sent(&self) -> Option<(usize, Id, Vec<usize>, Vec<(usize, Option<Tag>)>)> { self.sent.as_deref().cloned() }

    // ---- events between synchronizations
    pub fn remember(&mut self) { for l in 0..2 { let s = Arc::new((self.image(l), self.oracle.side[l].clone(), self.crashed[l])); if !self.past[l].contains(&s) { self.past[l].push(s) } } }
    fn image(&self, l: usize) -> Disk { let mut d = self.d[l].clone(); d.flush_files(); d.flush_db(); d.flush_packs(); d }
    pub fn images(&self, l: usize) -> usize { self.past[l].len() }
    pub fn restore(&mut self, l: usize, n: usize) { if let Some(s) = self.past[l].get(n).cloned() { self.stray.retain(|x| x.0 != l); let answers: Vec<_> = (0..PATHS).map(|p| self.d[l].row(p).choice).collect(); self.d[l] = s.0.clone(); self.d[l].settle(); for p in 0..PATHS { if let (Some(k), None) = (answers[p], self.d[l].row(p).choice) { self.oracle.unanswered(if k == syncia_core::Keep::Mine { l } else { 1 - l }, p) } } self.oracle.side[l] = s.1.clone(); for p in 0..PATHS { let r = [0, 1].map(|l| self.d[l].row(p)); if r.iter().all(|r| r.card.is_some()) { for w in 0..2 { if r[w].choice == Some(syncia_core::Keep::Mine) || r[1 - w].choice == Some(syncia_core::Keep::Theirs) { self.oracle.still_answered(w, p) } else { self.oracle.unanswered(w, p) } } } } /* an answer counts if one of them still knows it */ if l == 1 { let chain: Vec<Id> = self.d[1].db().points().collect(); self.untold.retain(|x| chain.contains(&Id(x.0 as u128))) } for (id, v, since) in std::mem::take(&mut self.joins) { if self.d.iter().all(|d| d.db().head.point.is_some_and(|x| x.0 < id as u128)) { self.oracle.unjoin(v, since) } else { self.joins.push((id, v, since)) } } self.up[l] = false; self.engine[l] = None; self.crashed[l] = s.2; self.at_flush[l] = (self.d[l].flushes, s.1.now.clone()); self.before_flush[l] = s.1.now.clone();
        // In this state a file was made and deleted again before Syncia ever looked, and meanwhile the other laptop got it from another state.
        // A version that had not come to the other laptop again since that one was restored too: this one had the only copy, and the person took it back.
        for p in 0..PATHS { for x in 0..2 { if self.oracle.only_there(x, p) { self.oracle.no_promise_for(x, p) } } }
        for p in 0..PATHS { let (r, name) = (self.d[l].row(p), path(p)); let known = self.d[l].db().past().any(|x| x.path == name) || !self.d[l].packs.is_empty(); if self.d[l].live(p) == 0 && r.agreed == Some(None) && r.seen.is_none() && !known { self.oracle.never_there(l, p) } }
        // Nothing was agreed since this state was made: the other laptop's records are as they were then, and cannot tell of a deletion on this one.
        for p in 0..PATHS { for x in 0..2 { let r = self.d[x].row(p); let older = self.d[x].db().head.point.is_none_or(|h| self.d[1 - x].db().points().any(|y| y == h)); if self.d[x].live(p) == 0 && r.seen.is_none() && r.agreed.flatten().is_none() && r.card.is_none() && r.lost.is_empty() && !self.d[x].db().past().any(|k| number(&k.path) == p) { if older { self.oracle.unknown_here(x, p) } if self.d[1 - x].row(p).card.is_none() { self.oracle.never_heard(x, p) } } } }
        if self.d[l].db().head.point == self.d[1 - l].db().head.point { for p in 0..PATHS { for x in 0..2 { self.oracle.not_told(x, p);  } } }
        self.oracle.excuse() } }
    pub fn lose_db(&mut self, l: usize) { self.stray.retain(|x| x.0 != l); for p in 0..PATHS { if self.d[l].live(p) == 0 && (self.cards()[p] || !self.d[l].row(p).lost.is_empty() || self.d[l].nameless(p)) { self.oracle.accepts_gone(l, p) } let o = &self.d[1 - l]; let r = o.row(p); if o.live(p) == 0 && self.d[l].live(p) == 0 && r.seen.is_none() && r.agreed.flatten().is_none() && r.lost.is_empty() && r.card.is_none() { self.oracle.accepts_gone(1 - l, p) } /* power cuts took it from both, and only the lost records told of it */ } self.d[l].db = vec![Arc::new(MemDb::default())]; self.d[l].db_before = Arc::new(MemDb::default()); self.d[l].packs.clear(); self.up[l] = false; self.engine[l] = None; self.crashed[l] = false; self.oracle.no_promise(l); self.oracle.excuse() }
    pub fn start(&mut self, plan: Vec<(u32, Fault)>) { for d in &mut self.d { d.busy = None } if let Some(m) = self.wire[0].take() { self.wire[1] = Some(m) } self.late = None; self.plan = plan; self.ops = 0; self.cut = false; self.interrupted = false; self.dead = [false; 2] }
    pub fn retag(&mut self, l: usize, p: usize, tag: Tag) { let d = &mut self.d[l]; let c = d.live(p); for f in [&mut d.files, &mut d.safe] { if let Some(b) = f.get_mut(&live(p)) { if b.c == c { b.tag = tag } } } for o in &mut d.log { if let Op::Write(n, b) = o { if is_live(n, p) && b.c == c { b.tag = tag } } } }
    /// The state without version numbers and history: per laptop, and per laptop and path, only how things relate to each other.
    pub fn sketch(&self) -> [u32; 2 + 2 * PATHS] {
        let mut out = [0; 2 + 2 * PATHS]; let mut bits = |at: usize, v: &[(u32, u32)]| { let mut x = 0u32; for &(n, of) in v { debug_assert!(n < of); x = x.wrapping_mul(of).wrapping_add(n) } out[at] = x.wrapping_mul(8) + (at as u32 >= 2) as u32 };
        for l in 0..2 { let (d, o) = (&self.d[l], &self.d[1 - l]); let (db, other) = (d.db(), o.db()); let last = d.packs.last();
            let head = &db.head; let theirs = &other.head; let passed = |db: &MemDb, id: Id| db.points().any(|x| x == id); let offer = head.offer.as_ref().map_or(0, |x| if Some(x.id) == theirs.point { 1 } else { 2 });
            bits(l, &[(self.up[l] as u32, 2), (self.crashed[l] as u32, 2), (d.db_dirty() as u32, 2), (!d.log.is_empty() as u32, 2), (match head.point { None => 0, x if x == theirs.point => 1, Some(x) if passed(other, x) => 2, _ => 3 }, 4), (db.points().any(|c| passed(other, c)) as u32, 2), (offer, 3), (d.packs.len().min(2) as u32, 3), (last.map_or(0, |k| 1 + k.1 as u32 + 2 * passed(db, k.0.id) as u32), 5), (last.is_some_and(|k| d.get(&At::Ready(k.0.no)).is_some()) as u32, 2), (db.past().any(|x| !other.had(&x.path, &x.hash)) as u32, 2)]);
            for p in 0..PATHS { let (r, here, there) = (d.row(p), d.live(p), o.live(p)); let yes = |b: bool| (b as u32, 2); let name = path(p);
                let item = d.item(p); let spot = |n: Option<At>| yes(n.is_some_and(|n| d.get(&n).is_some()));
                let offered = head.offer.as_ref().and_then(|x| x.puts.iter().find(|i| i.path == name).map(|i| 3 + (text(i.new) == here) as u32).or_else(|| x.notes.iter().find_map(|n| match n { Note::Same { path, version } if *path == name => Some(1 + (text(*version) == here) as u32), _ => None }))).unwrap_or(0);
                bits(2 + 2 * l + p, &[(if here == 0 { 0 } else if here >= GARBAGE { 1 } else if here == there { 2 } else { 3 }, 4), (match r.agreed { None => 0, Some(None) => 1, Some(c) if text(c) == here => 2, _ => 3 }, 4), yes(r.card.is_some()), yes(r.doubt), yes(!r.lost.is_empty()), yes(r.loses), yes(text(r.here()) == here), yes(d.safe.get(&live(p)).map_or(0, |b| b.c) == here), yes(db.had(&name, &hash(here))),
                    (item.map_or(0, |(_, _, i)| if i.refused { 1 } else if text(i.version()) == here { 2 } else if text(i.base) == here { 3 } else { 4 }), 5), spot(item.map(|i| At::New(i.0, i.1))), spot(item.map(|i| At::Old(i.0, i.1))), (offered, 5)]) }
        }
        out
    }
    pub fn key_same(&self, o: &World) -> bool { self.wrong.is_none() && self.d == o.d && self.oracle == o.oracle && self.up == o.up }
    /// Everything that decides what can happen from here on, for finding states visited before.
    pub fn key(&self) -> impl std::hash::Hash + Eq + '_ { ((&self.d, &self.engine, &self.viewed, &self.compared), &self.oracle, &self.up, &self.crashed, &self.past, &self.wrong, self.torn, &self.untold, &self.joins, (self.cuts, self.flaws, self.emptied, self.pruned, &self.stray, &self.over, &self.wire)) }
}
