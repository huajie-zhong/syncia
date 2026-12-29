//! The protocol under test: design/spec/consistency.md as code, on the simulated disk. It never sees the oracle.
//! `w.has("name")` switches on a planted mistake (mutations.rs).
use crate::{oracle::GARBAGE, sim::*};
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)] pub struct Row { pub agreed: Option<u8>, pub held: Option<Blob>, pub none_held: bool, pub ask: bool, pub lost: Option<Blob>, pub seen: u8, pub loses: bool }      // loses: a person decided against this version and it is still here; none_held: a card whose other side has no file
impl Row { pub fn card(&self) -> bool { self.held.is_some() || self.none_held } fn hold(&mut self, theirs: Option<Blob>) { self.held = theirs; self.none_held = theirs.is_none() } fn theirs(&self) -> u8 { self.held.map_or(0, |b| b.c) } fn free(&mut self) { self.held = None; self.none_held = false; self.ask = false; self.lost = None } }
#[derive(Clone, PartialEq, Eq, Hash, Debug)] pub enum Note { Base(usize, u8), Hold { p: usize, sides: [Option<Blob>; 2], forget: bool }, Put(Item) }
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)] pub struct Item { pub p: usize, pub base: u8, pub blob: Blob, pub refused: bool }                             // blob.c 0: delete
#[derive(Clone, PartialEq, Eq, Hash, Debug)] pub struct Offer { pub id: u32, pub notes: Vec<Note>, pub memory: Option<Memory> }
/// What the sender remembers of paths that are gone, and since which checkpoints that is complete.
#[derive(Clone, PartialEq, Eq, Hash, Debug)] pub struct Memory { pub past: Vec<(usize, u8, u32)>, pub chain: Vec<u32> }
#[derive(Clone, PartialEq, Eq, Hash, Debug)] pub struct Pack { pub id: u32, pub items: Vec<Item> }
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct Db { pub rows: Vec<Row>, pub point: Option<u32>, pub offer: Option<Offer>, pub past: Vec<(usize, u8, u32)>, pub chain: Vec<u32>, pub released: u32, pub count: u32, pub recorded: Vec<u32> }      // recorded: batches whose packs are still there
impl Db {
    pub fn start(n: usize) -> Self { Db { rows: (0..n).map(|p| Row { agreed: Some(START[p]), seen: START[p], ..Row::default() }).collect(), point: Some(0), chain: vec![0], ..Db::default() } }
    pub fn empty(n: usize) -> Self { Db { rows: vec![Row::default(); n], ..Db::default() } }
    fn agree(&mut self, p: usize, c: Option<u8>, id: u32) { if let Some(old) = self.rows[p].agreed { if old != 0 && Some(old) != c { self.past.push((p, old, id)) } } self.rows[p].agreed = c; self.rows[p].loses = false; if c.is_some() { self.rows[p].lost = None } }
    /// Afterwards both remember the same: everything either of them knew, complete since a checkpoint that both had passed.
    fn merge(&mut self, other: &Memory) { for x in &other.past { if !self.past.contains(x) { self.past.push(*x) } } self.past.sort_by_key(|x| x.2); self.chain.retain(|c| other.chain.contains(c)) }
    /// `files`: what is there now. An agreed file that is gone is about to be listed; the other side must learn of it too.
    fn memory(&self, files: &[u8], id: u32) -> Memory { let mut past = self.past.clone(); for (p, r) in self.rows.iter().enumerate() { if let Some(c) = r.agreed { if c != 0 && c != files[p] { past.push((p, c, id)) } } } Memory { past, chain: self.chain.clone() } }
    fn pass(&mut self, id: u32) { self.point = Some(id); self.chain.push(id); self.recorded.push(id); self.count += 1 }
}

/// The watcher: a file that was here, sent or not, leaves its path in the list when it goes.
pub fn noticed(d: &mut Disk, p: usize, blind: bool) {
    let (now, row) = (d.live(p), &d.db().rows[p]); if row.seen == now { return }
    let mut db = d.db().clone(); let r = &mut db.rows[p]; if now == 0 && r.seen != 0 && r.agreed != Some(r.seen) && !blind { db.past.push((p, r.seen, db.point.unwrap_or(0))) } db.rows[p].seen = now; d.commit(db)
}
/// One connection, from boot to idle. Err: a power cut or a broken link ended it.
pub fn sync(w: &mut World) -> R<()> {
    for l in 0..2 { if !w.up[l] { recover(w, l)?; w.up[l] = true; w.crashed[l] = false; w.settled(l) } }
    for l in 0..2 { for p in 0..PATHS { let blind = w.has("local"); noticed(&mut w.d[l], p, blind) } }
    w.send(0)?; w.send(1)?;
    for l in 0..2 { settle(w, l)? }
    if !known(w) && !w.has("settlefirst") { for l in 0..2 { checkpoint(w, l)? } }                      // "agreed: none" for a file that is there must not overtake its own landing
    w.looked(); let known = known(w); let notes: Vec<Note> = (0..PATHS).filter_map(|p| if known { compare(w, p) } else { reconcile(w, p) }).collect();
    let news = !w.has("tell") && (0..2).any(|l| w.d[l].db().past.iter().any(|x| w.d[1 - l].db().past.iter().all(|y| y.0 != x.0 || y.1 != x.1)));      // a deletion the other side never heard of is told even if no file differs
    if !notes.is_empty() || !known || news { exchange(w, 0, notes, !known)? }
    for s in 0..2 {
        let d = &w.d[s]; let db = d.db();
        let notes: Vec<Note> = (0..PATHS).filter(|&p| !db.rows[p].card() && !db.rows[p].ask && db.rows[p].agreed != Some(d.live(p))).map(|p| Note::Put(Item { p, base: db.rows[p].agreed.unwrap_or(0), blob: d.get(Name::Live(p)).unwrap_or(gone(w, s, p)), refused: false })).collect();
        if !notes.is_empty() { exchange(w, s, notes, false)? }
    }
    for l in 0..2 { checkpoint(w, l)? }
    w.send(0)
}
fn gone(w: &World, s: usize, p: usize) -> Blob { Blob { c: 0, ..w.d[s].get(Name::Live(p)).or(w.d[1 - s].get(Name::Live(p))).unwrap_or(w.d[s].db().rows[p].held.unwrap_or(w.blank())) } }

/// The other laptop did it, only its answer was lost.
fn settle(w: &mut World, l: usize) -> R<()> { let at: Vec<u8> = (0..PATHS).map(|p| w.d[l].live(p)).collect(); if let Some(o) = w.d[l].db().offer.clone() { if Some(o.id) == w.d[1 - l].db().point && !w.has("nodup") { let ask: Vec<bool> = w.d[l].db().rows.iter().map(|r| r.ask).collect(); let notes = o.notes.clone(); adopt(w, l, o)?; let mut db = w.d[l].db().clone(); for p in 0..PATHS { let equal = notes.iter().any(|n| matches!(n, Note::Base(q, c) if *q == p && *c == at[p])); db.rows[p].ask |= ask[p] && !equal && !w.has("unask") } w.d[l].commit(db) } } Ok(()) }
fn known(w: &World) -> bool { let (a, b) = (w.d[0].db(), w.d[1].db()); a.point.is_some() && b.point.is_some() && (a.point == b.point || w.has("count") && a.count == b.count || w.has("blind")) }

/// Changed by hand since the last agreement, or since the last offer: a file put back to the agreed content after something else was offered is a change too.
fn changed(w: &World, l: usize, p: usize) -> bool {
    let (db, live) = (w.d[l].db(), w.d[l].live(p)); let offered = db.offer.iter().flat_map(|o| &o.notes).find_map(|n| match n { Note::Put(i) if i.p == p => Some(i.blob.c), Note::Base(q, c) if *q == p => Some(*c), _ => None });
    db.rows[p].agreed != Some(live) || offered.is_some_and(|c| c != live) && !w.has("putback")
}
/// Confirmed once, and now on neither laptop, because both lost power.
fn missed(w: &World, p: usize) -> bool { !w.has("unsaid") && (0..2).any(|l| w.d[l].db().rows[p].lost.is_some_and(|b| (0..2).all(|x| w.d[x].live(p) != b.c))) }
/// Records fit together: only what is not an ordinary one-sided change needs a note.
fn compare(w: &World, p: usize) -> Option<Note> {
    let live = [0, 1].map(|l| w.d[l].live(p)); let row = [0, 1].map(|l| &w.d[l].db().rows[p]); let changed = [0, 1].map(|l| changed(w, l, p));
    let hold = || Some(Note::Hold { p, sides: [0, 1].map(|l| w.d[l].get(Name::Live(p))), forget: false }); let special = row.iter().any(|r| r.card() || r.ask);
    if live[0] == live[1] && missed(w, p) { return if row[0].card() && row[1].card() && row[0].theirs() == live[1] && row[1].theirs() == live[0] { None } else { hold() } }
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
    if live[0] == live[1] { return if missed(w, p) { hold } else { Some(Note::Base(p, live[0])) } }
    if live[0] != 0 && live[1] != 0 { return hold }
    if (0..2).any(|l| w.d[l].db().rows[p].card()) && !w.has("cardlost") { return hold }
    if (0..2).any(|l| w.d[l].db().rows[p].loses) { return hold }                                      // the decision was not carried out yet
    if (0..2).any(|l| w.d[l].db().rows[p].ask) && !w.has("doubt") { return hold }                       // set back by a power cut, perhaps damaged
    let (has, lacks) = if live[0] != 0 { (0, 1) } else { (1, 0) }; let (h, k) = (w.d[has].db(), w.d[lacks].db());
    if k.rows[p].agreed.unwrap_or(0) != 0 && !w.has("pending") { return hold }                       // deleted here since the last meeting
    let listed = k.past.iter().any(|x| x.0 == p && (!w.has("content") || x.1 == live[has])); let complete = h.chain.iter().any(|x| k.chain.contains(x)) && (k.offer.is_none() || w.has("open")) || w.has("pruned");
    if w.has("copy") || !listed && complete { return Some(Note::Base(p, 0)) }                          // never seen there: new
    if w.has("autodelete") && listed { return Some(Note::Base(p, live[has])) }
    hold
}

/// One batch from s. The number is durable at s before it leaves, and is never offered twice.
fn exchange(w: &mut World, s: usize, notes: Vec<Note>, fresh: bool) -> R<()> {
    let r = 1 - s; let id = match &w.d[s].db().offer { Some(o) if w.has("reuse") => o.id, _ => w.id() }; let memory = (!w.has("merge")).then(|| w.d[s].db().memory(&(0..PATHS).map(|p| w.d[s].live(p)).collect::<Vec<_>>(), id)); let offer = Offer { id, notes, memory };
    w.op(s)?; let mut db = w.d[s].db().clone(); db.offer = Some(offer.clone()); w.d[s].commit(db); w.op(s)?; w.d[s].flush_db();
    w.send(s)?;
    let mut items: Vec<Item> = offer.notes.iter().filter_map(|n| if let Note::Put(i) = n { Some(*i) } else { None }).collect();
    if !items.is_empty() {
        for i in &mut items { let row = &w.d[r].db().rows[i.p]; i.refused = !w.has("nocheck") && (row.card() || changed(w, r, i.p) && i.blob.c != w.d[r].live(i.p)) }
        if w.d[r].db_dirty() && !w.has("order") { w.op(r)?; w.d[r].flush_db() }                                                          // a durable pack must not follow a lost record
        w.op(r)?; w.d[r].add_pack(Pack { id, items: items.clone() }); w.op(r)?; if !w.has("noflush") { w.d[r].flush_packs() }
        for i in &items { if !i.refused && i.blob.c != 0 { w.op(r)?; w.d[r].write(Name::New(id, i.p), i.blob) } }
        w.op(r)?; let any = items[0].blob; w.d[r].write(Name::Ready(id), any);                                      // from here on swaps may have begun
        for i in &mut items { if !i.refused { i.refused = !swap(w, r, id, i)? } }
    }
    w.op(r)?; let mut db = w.d[r].db().clone(); if fresh { db.count = 0 } if let Some(m) = &offer.memory { db.merge(m) }
    record(&mut db, r, &offer.notes, &items, id); db.offer = None; w.d[r].commit(db); if items.is_empty() { w.op(r)?; w.d[r].flush_db() }
    for n in &offer.notes { if let Note::Base(p, _) = n { w.recorded(*p, id) } }
    w.send(r)?; if fresh { let mut db = w.d[s].db().clone(); db.count = 0; w.d[s].commit(db) }
    adopt(w, s, offer)?; for i in &items { if !i.refused && i.blob.c != 0 { w.oracle.promise(r, i.p, i.blob.tag) } } Ok(())
}
fn record(db: &mut Db, l: usize, notes: &[Note], items: &[Item], id: u32) {
    for n in notes { match n {
        Note::Base(p, c) => { db.agree(*p, Some(*c), id); db.rows[*p].free() }
        Note::Hold { p, sides, forget } => { if *forget { db.agree(*p, None, id) } db.rows[*p].hold(sides[1 - l]); db.rows[*p].ask = false; if db.rows[*p].lost.is_some_and(|b| sides.iter().any(|s| s.map_or(0, |s| s.c) == b.c)) { db.rows[*p].lost = None } }
        Note::Put(_) => {}
    } }
    for i in items { if i.refused { db.rows[i.p].hold((i.blob.c != 0).then_some(i.blob)) } else { db.agree(i.p, Some(i.blob.c), id) } }
    db.pass(id);
}
/// The sender records what the receiver did.
fn adopt(w: &mut World, s: usize, o: Offer) -> R<()> {
    let r = &w.d[1 - s].clone(); w.op(s)?; let mut db = w.d[s].db().clone();      // r: what the answer said; the other laptop may lose power right after it
    let mut late = vec![];
    let items: Vec<Item> = o.notes.iter().filter_map(|n| if let Note::Put(i) = n { let no = r.db().rows[i.p].card(); if no { late.push((i.p, r.get(Name::Live(i.p)))) } Some(Item { refused: no, ..*i }) } else { None }).collect();
    record(&mut db, s, &o.notes, &items, o.id); for (p, b) in late { db.rows[p].hold(b) } db.offer = None; let known: Vec<usize> = w.d[s].db().past.iter().map(|x| x.0).collect(); if o.memory.is_some() { db.merge(&r.db().memory(&(0..PATHS).map(|p| r.live(p)).collect::<Vec<_>>(), o.id)) }
    let taught = r_past(r).any(|p| !known.contains(&p)); w.d[s].commit(db); if s == 0 { w.answered(o.id) } if taught && !w.has("teach") { w.op(s)?; w.d[s].flush_db() } Ok(())      // a deletion this laptop had never heard of must not be forgotten in a power cut
}

fn r_past(d: &Disk) -> impl Iterator<Item = usize> + '_ { d.db().past.iter().map(|x| x.0) }
/// Takes the old file out, looks at what came out, puts the new one in. false: somebody saved first.
fn swap(w: &mut World, r: usize, id: u32, i: &Item) -> R<bool> {
    let (live, new, out) = (Name::Live(i.p), Name::New(id, i.p), Name::Out(id, i.p));
    let i = &Item { base: if w.has("trust") { w.d[r].db().rows[i.p].agreed.unwrap_or(0) } else { i.base }, ..*i };
    w.op(r)?; if w.d[r].live(i.p) == i.blob.c { w.matched(r, i.p, i.blob.tag); if i.blob.c != 0 && !w.has("spare") { w.op(r)?; w.d[r].drop_file(new) } return Ok(true) }                                    // the same already
    if w.d[r].live(i.p) != i.base && !w.has("nocheck") { return Ok(false) }
    if w.d[r].get(live).is_some() {
        w.op(r)?; w.d[r].rename(live, out, false);
        w.op(r)?; if w.d[r].get(out).map_or(0, |b| b.c) != i.base && !w.has("nocheck") { w.op(r)?; if !w.d[r].rename(out, live, w.has("gap")) { w.d[r].put_aside(out); } return Ok(false) }
    }
    if i.blob.c != 0 { w.op(r)?; return Ok(w.d[r].rename(new, live, w.has("gap"))) }
    Ok(true)                                                                                        // a file created from here on is an edit after the deletion
}

/// The second flush. A pack is given up only after it.
fn checkpoint(w: &mut World, l: usize) -> R<()> {
    let Some(last) = w.d[l].packs().last().map(|p| p.id) else { return Ok(()) };
    if !w.has("early") { w.op(l)?; w.d[l].flush_files() }
    w.op(l)?; let mut db = w.d[l].db().clone(); db.released = last; db.recorded.clear(); w.d[l].commit(db); w.op(l)?; w.d[l].flush_db();
    w.op(l)?; w.d[l].forget_packs(last); if w.has("early") { w.op(l)?; w.d[l].flush_files() } w.op(l)?; w.d[l].release(last); Ok(())
}

/// Before anything else after a start (consistency.md 4, safety.md 20). May itself be cut at every step.
fn recover(w: &mut World, l: usize) -> R<()> {
    let released = w.d[l].db().released; let packs: Vec<Pack> = w.d[l].packs().into_iter().filter(|p| p.id > released).collect(); let mut db = w.d[l].db().clone(); let crashed = w.crashed[l];
    if db.point.is_none() && !w.has("slots") { for (id, p) in w.d[l].outs() { if w.d[l].live(p) == 0 { db.rows[p].lost = w.d[l].get(Name::Out(id, p)); } } }      // records lost in the middle of a swap: nobody knows whether the file was being replaced or deleted, so it is shown
    let mut held = vec![]; let mut done = [false; PATHS]; let early = !w.has("late");
    if early { for k in &packs { if w.d[l].get(Name::Ready(k.id)).is_none() {                         // its swaps never began: prepare it again as a whole
        for i in k.items.iter() { if !w.pick("prep-refused", !i.refused && i.blob.c != 0, !i.refused || i.blob.c != 0) { continue } w.op(l)?; w.d[l].write(Name::New(k.id, i.p), i.blob) }
        w.op(l)?; w.d[l].write(Name::Ready(k.id), k.items[0].blob);
    } } }
    for p in 0..PATHS {
        let Some((id, i)) = packs.iter().rev().find_map(|k| k.items.iter().find(|i| i.p == p && !i.refused).map(|i| (k.id, *i))) else { continue };
        let live = w.d[l].live(p); let (new, out) = (Name::New(id, p), Name::Out(id, p)); let taken = w.d[l].get(out).is_some();
        let swapped = if w.has("noprep") { taken } else if i.blob.c != 0 { w.d[l].get(Name::Ready(id)).is_some() && w.d[l].get(new).is_none() } else { taken };
        let came_out = w.d[l].get(out).map_or(0, |b| b.c); let own = |other: bool| packs.iter().any(|k| k.items.iter().any(|x| (x.p == p) != other && x.blob.c == i.base)); let torn = came_out >= GARBAGE && own(false); let torn = w.pick("torn-any", torn, came_out < GARBAGE && own(false)); let torn = w.pick("torn-other", torn, came_out >= GARBAGE && own(true));      // our own earlier landing, damaged
        if live == 0 && taken && came_out != i.base && !torn && !w.has("out") { w.op(l)?; w.d[l].rename(out, Name::Live(p), false); held.push((id, p)); continue }      // somebody's save came out, and the power went before it was put back
        let known = packs.iter().any(|k| k.items.iter().any(|x| x.p == p && (x.base == came_out || x.blob.c == came_out)));
        if live != 0 && live != i.blob.c && taken && !known && !torn && !w.has("ontop") { held.push((id, p)); continue }      // somebody's save came out, and after the power cut they saved again: still an edit of the old version
        if db.recorded.contains(&id) && db.rows[p].agreed != Some(i.blob.c) && !w.has("oldpack") { continue }                                // the records already know something newer
        if !w.has("offered") && db.offer.as_ref().is_some_and(|o| o.id > id && o.notes.iter().any(|n| matches!(n, Note::Put(x) if x.p == p && x.base == i.blob.c && x.blob.c == live) || matches!(n, Note::Base(q, c) if *q == p && *c == live && live != i.blob.c))) { done[p] = true; continue }      // it had landed, and what is there now was made from it and already offered
        done[p] = true;
        let ours = packs.iter().any(|k| k.items.iter().any(|x| x.p == p && x.base == live)); 
        let finish = if live == i.blob.c { false } else if w.has("overwrite") || live >= GARBAGE { true } else if swapped { false } else { if live == 0 { w.pick("taken-and", taken || i.base == 0, taken && i.base == 0) || w.has("missing") || !w.has("firstout") && packs.iter().any(|k| w.d[l].get(Name::New(k.id, p)).is_some() && (w.d[l].get(Name::Out(k.id, p)).is_some() || k.items.iter().any(|x| x.p == p && x.base == 0))) } else { ours } };
        if finish {
            let there = |w: &World| w.d[l].get(Name::Live(p)).is_some(); let was = there(w);
            if i.blob.c != 0 && early && w.d[l].get(new).map_or(true, |b| b.c != i.blob.c) { w.op(l)?; w.d[l].write(new, i.blob) }      // from here on it is a swap like any other
            if w.pick("gone-late", was && !there(w), false) && !w.has("nolook") { held.push((id, p)); continue }                             // deleted while recovery was running
            if there(w) {
                w.op(l)?; if !there(w) { held.push((id, p)); continue } let to = if taken || w.has("kept") || !w.d[l].rename(Name::Live(p), out, false) { w.d[l].put_aside(Name::Live(p)) } else { out };
                w.op(l)?; if w.d[l].get(to).map_or(0, |b| b.c) != live && !w.has("nolook") { w.op(l)?; w.d[l].rename(to, Name::Live(p), false); held.push((id, p)); continue }      // the same last look as in swap()
            }
            if i.blob.c != 0 { if !early { w.op(l)?; w.d[l].write(new, i.blob) } w.op(l)?; if !w.d[l].rename(new, Name::Live(p), w.has("nolook")) { held.push((id, p)) } }
        } else if live != i.blob.c && !swapped && !w.has("nobase") { held.push((id, p)) }
    }
    for &(id, p) in &held { if db.recorded.contains(&id) && !w.has("mute") { let b = packs.iter().find(|k| k.id == id).unwrap().items.iter().find(|i| i.p == p).unwrap().blob; db.rows[p].hold(w.pick("hold-gone", b.c != 0, b.c == 0).then_some(b)) } }
    for &(id, p) in &held { let b = packs.iter().find(|k| k.id == id).unwrap().items.iter().find(|i| i.p == p).unwrap().blob; if b.c != 0 { db.rows[p].lost = Some(b) } }
    for k in &packs { if !db.recorded.contains(&k.id) { let items: Vec<Item> = k.items.iter().map(|i| Item { refused: i.refused || held.contains(&(k.id, i.p)), ..*i }).collect(); record(&mut db, l, &[], &items, k.id); db.offer = None } }
    if crashed && !w.has("noask") { for p in 0..PATHS {
        let sent = db.offer.as_ref().and_then(|o| o.notes.iter().find_map(|n| if let Note::Put(i) = n { (i.p == p).then_some(i.blob.c) } else if let (Note::Base(q, c), false) = (n, w.has("base")) { (*q == p).then_some(*c) } else { None }));
        let should = sent.or(db.rows[p].agreed); if (!done[p] || sent.is_some()) && (!db.rows[p].card() || !w.has("cardask")) && should.is_some() && should != Some(w.d[l].live(p)) { db.rows[p].ask = true }
        let gone = w.d[l].live(p) == 0 && db.rows[p].agreed.is_some_and(|c| c != 0) && db.offer.as_ref().is_some_and(|o| o.notes.iter().any(|n| matches!(n, Note::Base(q, 0) if *q == p)));
        let missing = w.d[l].live(p) == 0; let had = if missing { should } else if w.has("setback") { None } else { db.rows[p].agreed.filter(|&c| c != w.d[l].live(p)) };      // a save that was never confirmed and went with the power is not worth a question
        if let (true, Some(c)) = (db.rows[p].ask && !w.has("vanished"), had.filter(|&c| c != 0 || !missing)) { db.rows[p].lost = Some(Blob { c, ..w.blank() }) }      // if the other side lacks it too, that is not agreement
        if gone && !done[p] && !w.has("absent") { db.rows[p].ask = true }      // "agreed: none" also stands for "new, about to be copied", so it does not explain a missing file
    } }
    if w.has("forget") { w.op(l)?; w.d[l].forget_packs(u32::MAX) }
    w.op(l)?; w.d[l].flush_files(); w.op(l)?; if let Some(k) = packs.last() { db.released = k.id } db.recorded.clear(); w.d[l].commit(db); w.op(l)?; w.d[l].flush_db(); w.op(l)?; w.d[l].forget_packs(u32::MAX); w.op(l)?; w.d[l].release(u32::MAX); Ok(())
}

/// A person's answer on a card: the version on laptop `x` stays. Counts as a synchronization of its own.
pub fn choose(w: &mut World, p: usize, x: usize) -> bool {
    let live = [0, 1].map(|l| w.d[l].live(p)); let ok = w.up == [true; 2] && known(w) && (0..2).all(|l| { let r = &w.d[l].db().rows[p]; r.card() && r.theirs() == live[1 - l] }); if !ok { return false }
    let id = if w.has("choice") { 0 } else { w.id() };
    let memory = [0, 1].map(|l| w.d[l].db().memory(&(0..PATHS).map(|p| w.d[l].live(p)).collect::<Vec<_>>(), id)); let (merge, blind) = (!w.has("merge"), w.has("decided"));
    for l in 0..2 { let mut db = w.d[l].db().clone(); if merge { db.merge(&memory[1 - l]) } db.agree(p, Some(live[1 - x]), id); db.rows[p].loses = l != x && !blind; db.rows[p].free(); if id != 0 { db.pass(id) } db.offer = None; w.d[l].commit(db); w.d[l].flush_db() } true
}
/// The oldest entries of the list of past versions are dropped, and the checkpoints before them.
pub fn prune(d: &mut Disk) { let mut db = d.db().clone(); let Some(first) = db.past.first().map(|x| x.2) else { return }; db.past.retain(|x| x.2 != first); if let Some(at) = db.chain.iter().position(|&x| x == first) { db.chain.drain(..=at); } else { db.chain.clear() } d.commit(db); d.flush_db() }
