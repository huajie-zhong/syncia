//! The protocol under test: design/spec/consistency.md as code, on the simulated disk. It never sees the oracle.
//! `w.has("name")` switches on a planted mistake (mutations.rs).
use crate::{oracle::GARBAGE, sim::*};
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)] pub struct Row { pub agreed: Option<u8>, pub held: Option<Blob>, pub none_held: bool, pub ask: bool, pub lost: Vec<Blob>, pub seen: u8, pub loses: bool }      // loses: a person decided against this version and it is still here; none_held: a card whose other side has no file
impl Row { pub fn card(&self) -> bool { self.held.is_some() || self.none_held } fn hold(&mut self, theirs: Option<Blob>) { self.held = theirs; self.none_held = theirs.is_none() } fn theirs(&self) -> u8 { self.held.map_or(0, |b| b.c) } fn free(&mut self) { self.held = None; self.none_held = false; self.ask = false; self.lost.clear() } fn lose(&mut self, b: Blob) { if self.lost.iter().all(|x| x.c != b.c) { self.lost.push(b) } } }
#[derive(Clone, PartialEq, Eq, Hash, Debug)] pub enum Note { Base(usize, u8), Hold { p: usize, sides: [Option<Blob>; 2], forget: bool }, Put(Item) }
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)] pub struct Item { pub p: usize, pub base: u8, pub blob: Blob, pub refused: bool, pub busy: bool }                             // blob.c 0: delete; busy: another program has the file open, so it stays pending
#[derive(Clone, PartialEq, Eq, Hash, Debug)] pub struct Offer { pub id: u32, pub notes: Vec<Note>, pub memory: Option<Memory> }
/// What the sender remembers of paths that are gone, and since which checkpoints that is complete.
#[derive(Clone, PartialEq, Eq, Hash, Debug)] pub struct Memory { pub past: Vec<(usize, u8, u32)>, pub chain: Vec<u32> }
#[derive(Clone, PartialEq, Eq, Hash, Debug)] pub struct Pack { pub id: u32, pub items: Vec<Item> }
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct Db { pub rows: Vec<Row>, pub point: Option<u32>, pub offer: Option<Offer>, pub past: Vec<(usize, u8, u32)>, pub chain: Vec<u32>, pub released: u32, pub count: u32 }
impl Db {
    pub fn start(n: usize) -> Self { Db { rows: (0..n).map(|p| Row { agreed: Some(START[p]), seen: START[p], ..Row::default() }).collect(), point: Some(0), chain: vec![0], ..Db::default() } }
    pub fn empty(n: usize) -> Self { Db { rows: vec![Row::default(); n], ..Db::default() } }
    fn agree(&mut self, p: usize, c: Option<u8>, id: u32) { if let Some(old) = self.rows[p].agreed { if old != 0 && Some(old) != c { self.past.push((p, old, id)) } } self.rows[p].agreed = c; self.rows[p].loses = false; self.rows[p].lost.retain(|b| Some(b.c) != c) }
    /// Afterwards both remember the same: everything either of them knew, complete since a checkpoint that both had passed.
    fn merge(&mut self, other: &Memory) { for x in &other.past { if !self.past.contains(x) { self.past.push(*x) } } self.past.sort_by_key(|x| x.2); self.chain.retain(|c| other.chain.contains(c)) }
    /// `files`: what is there now. An agreed file that is gone is about to be listed; the other side must learn of it too.
    fn memory(&self, files: &[u8], id: u32) -> Memory { let mut past = self.past.clone(); for (p, r) in self.rows.iter().enumerate() { if let Some(c) = r.agreed { if c != 0 && c != files[p] { past.push((p, c, id)) } } } Memory { past, chain: self.chain.clone() } }
    fn pass(&mut self, id: u32) { self.point = Some(id); self.chain.push(id); self.count += 1 }
}

/// The watcher: a file that was here, sent or not, leaves its path in the list when it goes.
pub fn noticed(d: &mut Disk, p: usize, blind: bool) {
    let (now, row) = (d.live(p), &d.db().rows[p]); if row.seen == now { return }
    let mut db = d.db().clone(); let r = &mut db.rows[p]; if now == 0 && r.seen != 0 && r.agreed != Some(r.seen) && !blind { db.past.push((p, r.seen, db.point.unwrap_or(0))) } db.rows[p].seen = now; d.commit(db)
}
/// One connection, from boot to idle. Err: a power cut or a broken link ended it.
pub fn sync(w: &mut World) -> R<()> {
    for l in 0..2 { if !w.up[l] { recover(w, l)?; w.up[l] = true; w.crashed[l] = false; w.settled(l) } for p in 0..PATHS { let blind = w.has("local"); noticed(&mut w.d[l], p, blind) } }
    if !w.has("twopacks") { for l in 0..2 { checkpoint(w, l)? } }                                       // so there is never more than one unfinished batch, and records never overtake their files
    w.send(0)?; w.send(1)?;
    let mut settled = false; for l in 0..2 { settled |= settle(w, l)? }
    if known(w) && !w.has("stale") { for l in 0..2 { if w.d[l].db().offer.is_some() { w.op(l)?; let mut db = w.d[l].db().clone(); db.offer = None; w.d[l].commit(db); w.op(l)?; w.d[l].flush_db() } } }      // the other side is where it was before that offer, so the offer is void
    w.looked(); let known = known(w); let notes: Vec<Note> = (0..PATHS).filter_map(|p| if known { compare(w, p) } else { reconcile(w, p) }).collect();
    let news = !w.has("tell") && (0..2).any(|l| w.d[l].db().past.iter().any(|x| w.d[1 - l].db().past.iter().all(|y| y.0 != x.0 || y.1 != x.1)));      // a deletion the other side never heard of is told even if no file differs
    if !notes.is_empty() || !known || news || settled && !w.has("quietly") {      // what a late answer taught gets a checkpoint of its own, or a restored disk would seem to know it too
        exchange(w, 0, notes, !known)? }
    for s in 0..2 {
        let d = &w.d[s]; let db = d.db();
        let notes: Vec<Note> = (0..PATHS).filter(|&p| !db.rows[p].card() && !db.rows[p].ask && db.rows[p].agreed != Some(d.live(p))).map(|p| Note::Put(Item { p, base: db.rows[p].agreed.unwrap_or(0), blob: d.get(Name::Live(p)).unwrap_or(gone(w, s, p)), refused: false, busy: false })).collect();
        if !notes.is_empty() { if !w.has("twopacks") { checkpoint(w, s)? } exchange(w, s, notes, false)? }      // what it received is on disk before it sends anything built on it
    }
    for l in 0..2 { checkpoint(w, l)? }
    w.send(0)
}
fn gone(w: &World, s: usize, p: usize) -> Blob { Blob { c: 0, ..w.d[s].get(Name::Live(p)).or(w.d[1 - s].get(Name::Live(p))).unwrap_or(w.d[s].db().rows[p].held.unwrap_or(w.blank())) } }

/// The other laptop did it, only its answer was lost.
fn settle(w: &mut World, l: usize) -> R<bool> {
    let Some(o) = w.d[l].db().offer.clone().filter(|o| Some(o.id) == w.d[1 - l].db().point && !w.has("nodup")) else { return Ok(false) };
    let doubt = (0..PATHS).map(|p| w.d[l].db().rows[p].ask && !w.has("unask") && !o.notes.iter().any(|n| matches!(n, Note::Base(q, c) if *q == p && *c == w.d[l].live(p)))).collect(); let r = w.d[1 - l].clone(); adopt(w, l, o, doubt, &r)?; Ok(true)      // doubt stays, in the same commit
}
fn known(w: &World) -> bool { let (a, b) = (w.d[0].db(), w.d[1].db()); a.point.is_some() && b.point.is_some() && (a.point == b.point || w.has("count") && a.count == b.count || w.has("blind")) }

/// Changed by hand since the last agreement.
fn changed(w: &World, l: usize, p: usize) -> bool { w.d[l].db().rows[p].agreed != Some(w.d[l].live(p)) }
/// Confirmed once, and now on neither laptop, because both lost power.
fn missed(w: &World, p: usize) -> bool { !w.has("unsaid") && (0..2).any(|l| w.d[l].db().rows[p].lost.iter().any(|b| (0..2).all(|x| w.d[x].live(p) != b.c))) }
/// Records fit together: only what is not an ordinary one-sided change needs a note.
fn compare(w: &World, p: usize) -> Option<Note> {
    let live = [0, 1].map(|l| w.d[l].live(p)); let row = [0, 1].map(|l| &w.d[l].db().rows[p]); let changed = [0, 1].map(|l| changed(w, l, p));
    let hold = || Some(Note::Hold { p, sides: [0, 1].map(|l| w.d[l].get(Name::Live(p))), forget: false }); let special = row.iter().any(|r| r.card() || r.ask);
    if missed(w, p) { return if row[0].card() && row[1].card() && row[0].theirs() == live[1] && row[1].theirs() == live[0] { None } else { hold() } }
    if live[0] == live[1] { return (special || changed[0] || changed[1]).then_some(Note::Base(p, live[0])) }
    if row[0].card() && row[1].card() && row[0].theirs() == live[1] && row[1].theirs() == live[0] { return None }
    if row.iter().any(|r| r.card()) { return hold() }
    if row.iter().any(|r| r.ask) { return hold() }                                                   // came back different after a power cut
    if changed[0] == changed[1] { return hold() }
    None
}
/// Records do not fit together: nothing is a change, the files are compared (consistency.md 5).
fn reconcile(w: &World, p: usize) -> Option<Note> {
    let live = [0, 1].map(|l| w.d[l].live(p)); let hold = Some(Note::Hold { p, sides: [0, 1].map(|l| w.d[l].get(Name::Live(p))), forget: true });
    if missed(w, p) { return hold } if live[0] == live[1] { return Some(Note::Base(p, live[0])) }
    if live[0] != 0 && live[1] != 0 { return hold }
    if (0..2).any(|l| w.d[l].db().rows[p].card()) && !w.has("cardlost") { return hold }
    if (0..2).any(|l| w.d[l].db().rows[p].loses) { return hold }                                      // the decision was not carried out yet
    if (0..2).any(|l| w.d[l].db().rows[p].ask) && !w.has("doubt") { return hold }                       // set back by a power cut, perhaps damaged
    let (has, lacks) = if live[0] != 0 { (0, 1) } else { (1, 0) }; let (h, k) = (w.d[has].db(), w.d[lacks].db());
    if k.rows[p].agreed.unwrap_or(0) != 0 && !w.has("pending") { return hold }                       // deleted here since the last meeting
    let listed = k.past.iter().any(|x| x.0 == p && (!w.has("content") || x.1 == live[has])); let complete = h.chain.iter().any(|x| k.chain.contains(x)) || w.has("pruned");
    if w.has("copy") || !listed && complete { return Some(Note::Base(p, 0)) }                          // never seen there: new
    if w.has("autodelete") && listed { return Some(Note::Base(p, live[has])) }
    hold
}

/// One batch from s. The number is durable at s before it leaves, and is never offered twice.
fn exchange(w: &mut World, s: usize, notes: Vec<Note>, fresh: bool) -> R<()> {
    let r = 1 - s; let id = match &w.d[s].db().offer { Some(o) if w.has("reuse") => o.id, _ => w.id() }; let memory = (!w.has("merge")).then(|| w.d[s].db().memory(&(0..PATHS).map(|p| w.d[s].live(p)).collect::<Vec<_>>(), id)); let offer = Offer { id, notes, memory };
    w.op(s)?; let mut db = w.d[s].db().clone(); db.offer = Some(offer.clone()); w.d[s].commit(db); w.op(s)?; w.d[s].flush_db();
    let mut items: Vec<Item> = offer.notes.iter().filter_map(|n| if let Note::Put(i) = n { Some(*i) } else { None }).collect();
    w.wire(Message::Offer(s, offer.clone(), items.clone(), fresh)); w.send(s)?; w.arrived();
    let all = items.len(); for k in (0..all).rev() { let i = items[k]; if i.blob.c != 0 && w.d[s].live(i.p) != i.blob.c { if w.has("body") { items[k].blob = w.mixed(s, i.p) } else { items.remove(k); } } }      // read again for sending, and only what still is what was offered
    let answer = receive(w, r, &offer, &mut items, all, fresh)?;
    w.wire(Message::Answer(s, offer.clone(), Box::new(answer.clone()))); w.send(r)?; w.arrived();
    if fresh { let mut db = w.d[s].db().clone(); db.count = 0; w.d[s].commit(db) }
    adopt(w, s, offer, vec![false; PATHS], &answer)?; for i in &items { if !i.refused && !i.busy && i.blob.c != 0 { w.oracle.promise(r, i.p, i.blob.tag) } } Ok(())
}
/// What is on its way. A connection has one number, and both sides start it by finishing or dropping what they still had from the one before.
#[derive(Clone, PartialEq, Eq, Hash, Debug)] pub enum Message { Offer(usize, Offer, Vec<Item>, bool), Answer(usize, Offer, Box<Disk>) }
/// A message from an earlier connection: one laptop was frozen, or the network held it back.
pub fn late_message(w: &mut World, m: Message) -> R<()> { if !w.has("session") { return Ok(()) } match m { Message::Offer(s, o, mut items, fresh) => { let all = items.len(); receive(w, 1 - s, &o, &mut items, all, fresh)?; } Message::Answer(s, o, r) => adopt(w, s, o, vec![false; PATHS], &r)? } Ok(()) }
/// All of it works on this laptop's own disk and on what the message says, so it does not matter how long a frozen laptop takes for it.
fn receive(w: &mut World, r: usize, offer: &Offer, items: &mut [Item], all: usize, fresh: bool) -> R<Disk> {
    let id = offer.id; let mut twice = vec![];      // saved while the old file was out, and again: one of them is the file, the other goes to history, and the card names it
    if !items.is_empty() {
        for i in items.iter_mut() { let row = &w.d[r].db().rows[i.p]; i.refused = !w.has("nocheck") && (row.card() || changed(w, r, i.p) && i.blob.c != w.d[r].live(i.p)) }
        if w.d[r].db_dirty() && !w.has("order") { w.op(r)?; w.d[r].flush_db() }                                                          // a durable pack must not follow a lost record
        w.op(r)?; w.d[r].add_pack(Pack { id, items: items.to_vec() }); w.op(r)?; if !w.has("noflush") { w.d[r].flush_packs() }
        for i in items.iter() { if !i.refused && i.blob.c != 0 { w.op(r)?; w.d[r].write(Name::New(id, i.p), i.blob) } }
        w.op(r)?; let any = items[0].blob; w.d[r].write(Name::Ready(id), any);                                      // from here on swaps may have begun
        for i in items.iter_mut() { if !i.refused { match swap(w, r, id, i)? { Swap::Done => {} Swap::Edited => i.refused = true, Swap::Twice(b) => { i.refused = true; twice.push((i.p, b)) } Swap::Busy => i.busy = true } } }
    }
    w.op(r)?; let mut db = w.d[r].db().clone(); if fresh { db.count = 0 } if let Some(m) = &offer.memory { db.merge(m) }
    record(&mut db, r, &offer.notes, items, id); for (p, b) in twice { db.rows[p].lose(b) } db.offer = None; w.d[r].commit(db); if items.len() < all || items.is_empty() || items.iter().any(|i| i.busy) { w.op(r)?; w.d[r].flush_db(); if !items.is_empty() { w.op(r)?; w.d[r].harden() } }      // a batch on the disk does not show that a file was left out
    for n in &offer.notes { if let Note::Base(p, _) = n { w.recorded(*p, id) } }
    Ok(w.d[r].clone())
}
fn record(db: &mut Db, l: usize, notes: &[Note], items: &[Item], id: u32) {
    for n in notes { match n {
        Note::Base(p, c) => { db.agree(*p, Some(*c), id); let r = &mut db.rows[*p]; r.held = None; r.none_held = false; r.ask = false }
        Note::Hold { p, sides, forget } => { if *forget { db.agree(*p, None, id) } db.rows[*p].hold(sides[1 - l]); db.rows[*p].ask = false; }
        Note::Put(_) => {}
    } }
    for i in items { if i.busy { continue } if i.refused { db.rows[i.p].hold((i.blob.c != 0).then_some(i.blob)) } else { db.agree(i.p, Some(i.blob.c), id) } }
    db.pass(id);
}
/// The sender records what the receiver did.
fn adopt(w: &mut World, s: usize, o: Offer, doubt: Vec<bool>, r: &Disk) -> R<()> {
    w.op(s)?; let mut db = w.d[s].db().clone();      // r: what the answer said; the other laptop may lose power right after it
    let mut late = vec![];
    let items: Vec<Item> = o.notes.iter().filter_map(|n| if let Note::Put(i) = n { let no = r.db().rows[i.p].card(); if no { late.push((i.p, r.get(Name::Live(i.p)))) } Some(Item { refused: no, busy: !no && r.db().rows[i.p].agreed != Some(i.blob.c), ..*i }) } else { None }).collect();
    record(&mut db, s, &o.notes, &items, o.id); for (p, b) in late { db.rows[p].hold(b) } for (p, d) in doubt.into_iter().enumerate() { db.rows[p].ask |= d } db.offer = None; if o.memory.is_some() { db.merge(&r.db().memory(&(0..PATHS).map(|p| r.live(p)).collect::<Vec<_>>(), o.id)) }
    w.d[s].commit(db); if s == 0 { w.answered(o.id) } Ok(())
}

#[derive(PartialEq)] enum Swap { Done, Edited, Busy, Twice(Blob) }
/// Takes the old file out, looks at what came out, puts the new one in. Edited: somebody saved first.
fn swap(w: &mut World, r: usize, id: u32, i: &Item) -> R<Swap> {
    let (live, new, out) = (Name::Live(i.p), Name::New(id, i.p), Name::Out(id, i.p));
    let i = &Item { base: if w.has("trust") { w.d[r].db().rows[i.p].agreed.unwrap_or(0) } else { i.base }, ..*i };
    w.op(r)?; if w.d[r].live(i.p) == i.blob.c { w.matched(r, i.p, i.blob.tag); if i.blob.c != 0 && !w.has("spare") { w.op(r)?; w.d[r].drop_file(new) } return Ok(Swap::Done) }                                    // the same already
    if w.d[r].live(i.p) != i.base && !w.has("nocheck") { return Ok(Swap::Edited) }
    if w.d[r].get(live).is_some() {
        w.op(r)?; if w.d[r].busy(i.p) || !w.d[r].rename(live, out, false) { return Ok(if w.has("busy") { Swap::Edited } else { Swap::Busy }) }
        w.op(r)?; if w.d[r].get(out).map_or(0, |b| b.c) != i.base && !w.has("nocheck") { w.op(r)?; if w.d[r].rename(out, live, w.has("gap")) { return Ok(Swap::Edited) } let b = w.d[r].get(out).unwrap(); if w.pick("aside", true, false) { w.d[r].put_aside(out); } return Ok(Swap::Twice(b)) }
    }
    if i.blob.c != 0 { w.op(r)?; return Ok(if w.d[r].rename(new, live, w.has("gap")) { Swap::Done } else { Swap::Edited }) }
    Ok(Swap::Done)                                                                                        // a file created from here on is an edit after the deletion
}

/// Files, then records, then once more: NTFS can lose what was flushed only once. In the app a few unimportant renames go before the last flush.
fn flush(w: &mut World, l: usize, db: Option<Db>) -> R<()> { if !w.has("early") { w.op(l)?; w.d[l].flush_files() } w.op(l)?; if let Some(db) = db { w.d[l].commit(db) } let blind = w.has("local"); for p in 0..PATHS { noticed(&mut w.d[l], p, blind) } w.op(l)?; w.d[l].flush_db(); if !w.has("oneflush") && !w.has("early") { w.op(l)?; w.d[l].harden() } Ok(()) }
/// Only now, and it need not be flushed: a batch that is finished twice stays the same, as long as its slots are there.
/// So they are emptied one checkpoint later, when the number is sure.
fn give_up(w: &mut World, l: usize, id: u32) -> R<()> {
    w.op(l)?; let mut db = w.d[l].db().clone(); db.released = id; w.d[l].commit(db); if w.has("early") { w.op(l)?; w.d[l].flush_db(); w.op(l)?; w.d[l].flush_files() }
    w.op(l)?; let sure = if w.has("soon") { id } else { w.d[l].sure() }; let stay: Vec<_> = w.d[l].outs().into_iter().filter(|&(k, p)| !w.has("claim") && w.d[l].in_use(Name::Out(k, p)) || !w.has("slot") && late(&w.d[l], k, p)).collect(); w.d[l].release(sure, id, &stay); Ok(())
}
fn late(d: &Disk, id: u32, p: usize) -> bool { let c = d.get(Name::Out(id, p)).unwrap().c; let db = d.db(); c != d.live(p) && db.rows[p].agreed != Some(c) && !db.past.iter().any(|x| x.0 == p && x.1 == c) }
/// A program that had the old file open as it was taken out can still save into it. Every version that Syncia took out is in its list; anything else is such a save, and a person is told.
fn late_saves(d: &Disk, db: &mut Db) -> bool {
    let mut any = false; for (id, p) in d.outs() { if late(d, id, p) { let b = d.get(Name::Out(id, p)).unwrap(); db.rows[p].lose(b); db.past.push((p, b.c, id)); any = true } } any
}
/// The second flush. A pack is given up only after it.
fn checkpoint(w: &mut World, l: usize) -> R<()> {
    let mut db = w.d[l].db().clone(); if !w.has("slot") && late_saves(&w.d[l], &mut db) { w.op(l)?; w.d[l].commit(db) }
    let Some(last) = w.d[l].packs().last().map(|p| p.id) else { return if w.d[l].unsure() && !w.has("sender") { flush(w, l, None) } else { Ok(()) } };      // the sender's records too
    flush(w, l, None)?; give_up(w, l, last)
}

/// Before anything else after a start. After a power cut there is at most one unfinished batch, and it is finished like
/// any other: file by file, only where the disk shows exactly the steps of a swap. Everything else stays as it is, and
/// what differs from the records is doubted. May itself be cut at every step.
fn recover(w: &mut World, l: usize) -> R<()> {
    if !w.has("unflushed") { w.op(l)?; w.d[l].flush_db(); w.op(l)?; w.d[l].flush_packs() }                      // if only the program ended, what it wrote is there but may not be on disk yet
    let mut db = w.d[l].db().clone(); let crashed = w.crashed[l]; let pack = w.d[l].packs().into_iter().last(); let mut left: Vec<Item> = vec![];
    if !w.has("slot") && late_saves(&w.d[l], &mut db) { w.op(l)?; w.d[l].commit(db.clone()); w.op(l)?; w.d[l].flush_db() }      // before anything leaves a slot
    if let Some(k) = &pack { let recorded = db.chain.contains(&k.id);
        if crashed || w.pick("stopped", !recorded, recorded) {
            let began = w.d[l].get(Name::Ready(k.id)).is_some();
            if !began { for i in &k.items { if !i.refused && i.blob.c != 0 { w.op(l)?; w.d[l].write(Name::New(k.id, i.p), i.blob) } } w.op(l)?; w.d[l].write(Name::Ready(k.id), k.items[0].blob); }
            for i in &k.items { let row = &db.rows[i.p]; let asked = (row.card() || recorded && row.agreed != Some(i.blob.c)) && !w.has("asked");      // recorded, but not as landed: it was refused, or decided since
                if !i.refused && !finish(w, l, k.id, i, began, asked)? { left.push(*i) } }
        }
        if !recorded { let items: Vec<Item> = k.items.iter().map(|i| Item { refused: i.refused || left.contains(i), ..*i }).collect(); record(&mut db, l, &[], &items, k.id); db.offer = None }
    }
    if crashed && !w.has("noask") { for p in 0..PATHS {
        let sent = db.offer.as_ref().and_then(|o| o.notes.iter().find_map(|n| if let Note::Put(i) = n { (i.p == p).then_some(i.blob.c) } else if let (Note::Base(q, c), false) = (n, w.has("base")) { (*q == p).then_some(*c) } else { None }));
        let live = w.d[l].live(p); let should = sent.or(db.rows[p].agreed); if should != Some(live) { db.rows[p].ask = true }      // nothing known counts as different: it may be damaged
        let had = if live == 0 { should } else if w.has("setback") { None } else { db.rows[p].agreed.filter(|&c| c != live) };      // a save that was never confirmed and went with the power is not worth a question
        if let (true, Some(c)) = (db.rows[p].ask && !w.has("vanished"), had.filter(|&c| c != 0 || live != 0)) { if db.rows[p].lost.is_empty() { db.rows[p].lose(Blob { c, ..w.blank() }) } }      // if the other side lacks it too, that is not agreement
        if live == 0 && db.rows[p].agreed.is_some_and(|c| c != 0) && !w.has("absent") { db.rows[p].ask = true }      // "agreed: none" also stands for "new, about to be copied", so it does not explain a missing file
    } }
    for i in &left { if i.blob.c != 0 { db.rows[i.p].lose(i.blob) } }                            // the sender was told that this one is safe
    if let (true, Some(k)) = (w.has("forget"), &pack) { db.released = k.id; w.op(l)?; w.d[l].commit(db.clone()); w.d[l].flush_db() }
    let last = pack.map(|k| k.id); flush(w, l, Some(db))?; if let Some(k) = last { give_up(w, l, k)? } Ok(())
}
/// One file of an interrupted batch. false: the disk shows something that no swap leaves behind.
fn finish(w: &mut World, l: usize, id: u32, i: &Item, began: bool, asked: bool) -> R<bool> {
    let (live, new, out) = (Name::Live(i.p), Name::New(id, i.p), Name::Out(id, i.p)); let mut now = w.d[l].live(i.p); let slot = w.d[l].get(out).map(|b| b.c);
    if now == 0 && slot.is_some_and(|c| c != i.base) && !w.has("out") { w.op(l)?; w.d[l].rename(out, live, false); return Ok(false) }      // somebody's save came out, and the power went before it was put back
    if now == i.blob.c && w.d[l].get(new).is_some() && !asked && !w.has("spare") { w.op(l)?; w.d[l].drop_file(new) }
    if now == i.blob.c || asked { return Ok(true) }                                                      // a file with an open question is not touched
    let damaged = now >= GARBAGE && (now % 2 == 0 || w.has("seer")); let landed = began && i.blob.c != 0 && w.d[l].get(new).is_none();
    if landed && !damaged && !w.has("noprep") { return Ok(false) }                         // the new file had left its slot: what is here now came later
    // half of the damage in the simulator looks like an ordinary file
    if damaged {                                                                                        // half written before the cut
        if landed && i.blob.c != 0 { w.op(l)?; w.d[l].write(new, i.blob) }
        w.op(l)?; if slot.is_some() { w.d[l].put_aside(out); w.op(l)?; } w.d[l].rename(live, out, false);      // always through the slot, where the next recovery looks
        w.op(l)?; if w.d[l].get(out).map_or(0, |b| b.c) != now { w.op(l)?; w.d[l].rename(out, live, false); return Ok(false) } now = 0;
    }
    let slot = w.d[l].get(out).map(|b| b.c); if now != 0 && slot.is_some() { return Ok(false) }
    if i.blob.c != 0 && w.d[l].get(new).map_or(0, |b| b.c) != i.blob.c { w.op(l)?; w.d[l].write(new, i.blob) }      // it may be damaged too
    if now != 0 { return Ok(swap(w, l, id, i)? == Swap::Done) }
    if slot.is_none() && i.base != 0 && !w.has("missing") { return Ok(false) }                         // deleted after the power cut
    w.op(l)?; Ok(w.d[l].rename(new, live, w.has("gap")))
}

/// A person's answer on a card: the version on laptop `x` stays. Counts as a synchronization of its own.
pub fn choose(w: &mut World, p: usize, x: usize) -> bool {
    let live = [0, 1].map(|l| w.d[l].live(p)); let ok = w.up == [true; 2] && known(w) && (0..2).all(|l| { let r = &w.d[l].db().rows[p]; r.card() && r.theirs() == live[1 - l] }); if !ok { return false }
    let id = if w.has("choice") { 0 } else { w.id() };
    let memory = [0, 1].map(|l| w.d[l].db().memory(&(0..PATHS).map(|p| w.d[l].live(p)).collect::<Vec<_>>(), id)); let (merge, blind) = (!w.has("merge"), w.has("decided"));
    for l in 0..2 { let mut db = w.d[l].db().clone(); if merge { db.merge(&memory[1 - l]) } db.agree(p, Some(live[1 - x]), id); db.rows[p].loses = l != x && !blind; db.rows[p].free(); if id != 0 { db.pass(id) } db.offer = None; w.d[l].commit(db); w.d[l].flush_db() } true
}
/// The oldest entries of the list of past versions are dropped, and the checkpoints before them. Not while a power cut could still bring back a slot that needs the list.
pub fn prune(d: &mut Disk) { if !d.packs().is_empty() || !d.moved_for_good() { return } let mut db = d.db().clone(); let Some(first) = db.past.first().map(|x| x.2) else { return }; db.past.retain(|x| x.2 != first); if let Some(at) = db.chain.iter().position(|&x| x == first) { db.chain.drain(..=at); } else { db.chain.clear() } d.commit(db); d.flush_db() }
