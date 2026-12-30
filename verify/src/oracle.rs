//! The judge. It knows what people did and what is visible in the files, and nothing about the protocol: no counters,
//! checkpoints, packs or rows. It keeps every version for ever, with its full ancestry.
//!
//! A version is one act of a person: a save, a deletion, a decision on a card. The simulated disk carries a `Tag` beside
//! each content. Its number is private to this file, so protocol code can move a tag along but cannot look at it.

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)] pub struct Tag(u16);
#[derive(Clone, PartialEq, Eq, Hash, Debug)] struct Version { path: usize, parents: Vec<u16>, content: u8, joined: bool, seen: [bool; 2], by: Option<usize>, undoes: Option<u16>, loose: bool }
/// What one laptop's owner sees and remembers of each path; goes back together with a restored disk.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)] pub struct Side { pub now: Vec<u16>, promised: Vec<Option<u16>>, /** a question said that this version is not here any more */ gone: Vec<Option<u16>>, /** while there is no file: every deletion this laptop knows of, with the text that it lost. None of them may be undone without a question. */ pub deleted: Vec<Vec<(u16, u8)>> }
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Oracle { all: Vec<Version>, pub side: [Side; 2], excused: Vec<bool>, both: Vec<bool>, /** Each deletion is asked about. */ pub spare: bool, open_edit: [Vec<bool>; 2], third: bool }
/// Contents from here on are what a power cut left of an unfinished save; one number per laptop, never equal.
pub const GARBAGE: u8 = 200;

impl Oracle {
    pub fn new(start: &[u8]) -> (Self, Vec<Tag>) {
        let paths = start.len(); let all = (0..paths).map(|p| Version { path: p, parents: vec![], content: start[p], joined: false, seen: [true; 2], by: None, undoes: None, loose: false }).collect(); let ids: Vec<u16> = (0..paths as u16).collect();
        let s = Side { now: ids.clone(), promised: vec![None; paths], gone: vec![None; paths], deleted: vec![vec![]; paths] };
        (Oracle { all, side: [s.clone(), s], excused: vec![false; paths], both: vec![false; paths], spare: false, open_edit: [vec![false; paths], vec![false; paths]], third: false }, ids.into_iter().map(Tag).collect())
    }
    /// Any tag, for files that are not a person's.
    pub fn first(&self) -> Tag { Tag(0) }
    pub fn show(&self) -> String { let mut t = String::new(); for (i, v) in self.all.iter().enumerate() { t += &format!("  v{i}: path {} content {} from {:?} by {:?} seen {:?}{}{}\n", v.path, v.content, v.parents, v.by, v.seen, v.undoes.map_or(String::new(), |u| format!(" undoes v{u}")), if v.joined { " joined" } else { "" }) } t + &format!("  now {:?} {:?}", self.side[0].now, self.side[1].now) }
    /// `new` is `old`, or was made from it by a chain of acts of people.
    fn from(&self, new: u16, old: u16) -> bool { let mut todo = vec![new]; let mut i = 0; while i < todo.len() { let v = todo[i]; if v == old { return true } i += 1; let x = &self.all[v as usize]; for &q in &x.parents { if !todo.contains(&q) { todo.push(q) } } } false }
    /// May `new` take the place of `old` on laptop l without a question? Also if `old` only took something back, and `new` does not bring exactly that again.
    fn follows(&self, new: u16, old: u16, l: usize) -> bool {
        if self.content(old) == 0 {
            let mut gone = vec![]; let mut todo = self.all[old as usize].parents.clone(); while let Some(x) = todo.pop() { let v = &self.all[x as usize]; if v.seen == [true; 2] || v.parents.is_empty() { gone.push(x) } else { todo.extend(&v.parents) } }      // what both knew of it
            if !gone.is_empty() && (0..=new).any(|d| self.content(d) == 0 && self.from(new, d) && gone.iter().all(|&x| self.from(d, x) || self.all[d as usize].parents.iter().any(|&q| self.content(q) != 0 && self.from(x, q)))) { return true }
        }      // a new file, made after the same version was deleted there too
        if let (true, Some(m)) = (self.all[old as usize].loose, self.all[old as usize].undoes) { if self.follows(new, self.all[old as usize].parents[0], l) || self.follows(new, m, l) { return true } }
        // a person decided for a version that `new` was made from, against this one; the disk that got the answer may have been set back since
        if self.all.iter().any(|j| j.joined && j.content != self.content(old) && j.parents.contains(&old) && j.parents.iter().any(|&w| self.content(w) == j.content && self.from(new, w))) { return true }
        // the same text written independently on both: whoever continues from one of them has seen the text of the other
        if self.content(old) != 0 && (0..=new).any(|z| self.all[z as usize].path == self.all[old as usize].path && self.content(z) == self.content(old) && self.from(new, z) && !self.from(old, z) && !self.from(z, old)) { return true }
        // both had the same text, and `new` was made from one of them before Syncia noted that
        let mut alike = vec![old]; let mut i = 0; while i < alike.len() { let x = &self.all[alike[i] as usize]; if x.joined { for &q in &x.parents { if self.content(q) == self.content(old) && !alike.contains(&q) { alike.push(q) } } } i += 1 }
        if self.content(old) != 0 && alike[1..].iter().any(|&z| self.from(new, z)) { return true }
        // a decision that only confirmed a version which `new` was made from, against one that `new` has nothing of (`chose` in Syncia.tla)
        let o = &self.all[old as usize]; if o.joined && o.parents.iter().any(|&w| self.content(w) == o.content && self.from(new, w) && o.parents.iter().all(|&q| self.content(q) == o.content || !self.from(new, q) || self.from(w, q))) { return true }
        // taken back to a text that the other side had already received, or received later
        if self.content(old) != 0 && (0..old).any(|z| self.content(z) == self.content(old) && self.all[z as usize].seen == [true; 2] && self.from(old, z) && self.from(new, z) && !self.between(old, z).any(|v| self.from(new, v))) { return true }
        self.from(new, old) || self.all[old as usize].undoes.is_some_and(|m| self.from(new, m) && (self.all[old as usize].loose || !self.between(old, m).any(|v| self.from(new, v))))
    }
    /// `new` contains the confirmed version v. After a power cut v may stand for either of two saves of the same text.
    fn covers(&self, new: u16, v: u16) -> bool { let x = &self.all[v as usize]; self.from(new, v) || x.loose && self.from(new, x.parents[0]) }
    fn between(&self, new: u16, old: u16) -> impl Iterator<Item = u16> + '_ { (0..self.all.len() as u16).filter(move |&v| v != new && v != old && self.from(new, v) && self.from(v, old)) }
    /// x only took back changes that never left laptop l.
    fn local_undo(&self, x: u16, m: u16, l: usize) -> bool { self.all[x as usize].undoes == Some(m) && !self.between(x, m).any(|v| self.all[v as usize].seen[1 - l]) }
    fn add(&mut self, parents: Vec<u16>, content: u8, joined: bool, l: usize, path: usize) -> u16 { let mut seen = [false; 2]; seen[l] = true; self.all.push(Version { path, parents, content, joined, seen, by: Some(l), undoes: None, loose: false }); self.all.len() as u16 - 1 }
    fn content(&self, v: u16) -> u8 { self.all[v as usize].content }

    // ---- acts of people and of the world
    /// A save or a deletion (0). Going back to a content that both laptops had is an undo.
    pub fn write(&mut self, l: usize, p: usize, content: u8, down: bool) -> Tag {
        let now = self.side[l].now[p]; let undoes = (0..=now).rev().find(|&z| self.content(z) == content && self.all[z as usize].seen == [true; 2] && self.from(now, z));
        let v = self.add(vec![now], content, false, l, p); self.all[v as usize].undoes = undoes;
        let was = &self.all[now as usize]; if let (true, Some(&q)) = (was.joined, was.parents.iter().find(|&&q| self.content(q) == content)) { let x = &mut self.all[v as usize]; x.undoes = Some(q); x.loose = true }      // taking a decision back
        self.side[l].now[p] = v; self.open_edit[l][p] = true; if content == 0 { let had = self.content(now); self.side[l].deleted[p].push((v, had)) } else { self.side[l].deleted[p].clear() } if down { self.excused[p] = true } Tag(v)
    }
    /// A save into a file that is no longer at its path. It becomes the file only if Syncia puts it there.
    pub fn astray(&mut self, l: usize, p: usize, old: Tag, content: u8) -> Tag { self.excused[p] = true; Tag(self.add(vec![old.0], content, false, l, p)) }
    /// The person saw both versions and took the one on laptop `w`.
    pub fn choose(&mut self, p: usize, w: usize, content: u8) -> Tag { let other = self.side[1 - w].now[p]; self.all[other as usize].seen[w] = true; let v = self.add(vec![self.side[w].now[p], self.side[1 - w].now[p]], content, true, w, p); self.side[w].now[p] = v; for s in &mut self.side { s.deleted[p].clear() } Tag(v) }
    /// The card said that the file is missing on l, and the person decided knowing that.
    pub fn accepts_gone(&mut self, l: usize, p: usize) { let now = self.side[l].now[p]; if self.content(now) != 0 { let v = self.add(vec![now], 0, false, l, p); self.side[l].now[p] = v } }
    pub fn excuse_path(&mut self, p: usize) { self.excused[p] = true }
    /// A save that Syncia may not have recorded before the power went.
    pub fn unrecorded(&mut self, l: usize, p: usize) { if self.open_edit[l][p] { self.excused[p] = true } }
    /// A file made in the moment between "old one out" and "new one in", and deleted again before Syncia ran: nothing on the disk tells it from an unfinished swap.
    pub fn never_was(&mut self, l: usize, p: usize, aside: Tag) { let old = self.side[l].now[p]; let v = self.lift(aside.0, l); let e = self.add(vec![self.side[l].now[p]], 0, false, l, p); let x = &mut self.all[e as usize]; x.undoes = Some(v); x.loose = true; self.side[l].deleted[p].retain(|d| d.0 != old); self.side[l].now[p] = e; self.side[l].promised[p] = None }
    /// A power cut undid the deletion that a batch had started from, and the person deleted the file again before Syncia ran: the disk looks as if the batch had never begun.
    pub fn never_there(&mut self, l: usize, p: usize) { let now = self.side[l].now[p]; let old = now; if self.content(now) == 0 && self.all[now as usize].seen == [true; 2] { return } if let Some(v) = (0..now).rev().find(|&v| { let x = &self.all[v as usize]; x.path == p && x.content == 0 && x.seen == [true; 2] && self.from(now, v) }) { let e = self.add(vec![now], 0, false, l, p); let x = &mut self.all[e as usize]; x.undoes = Some(v); x.loose = true; self.side[l].deleted[p].retain(|d| d.0 != old); self.side[l].now[p] = e; self.side[l].promised[p] = None } }
    /// Both had made the same text, and `l` lost the record that they agree on it: it only knows of its own file again.
    pub fn not_agreed(&mut self, l: usize, p: usize) {
        let now = self.side[l].now[p]; let x = &self.all[now as usize]; if x.content == 0 || x.by == Some(l) && !x.joined { return }
        let own = (0..self.all.len() as u16).rev().find(|&v| { let y = &self.all[v as usize]; y.path == p && y.content == x.content && y.by == Some(l) && !y.joined && (x.joined && x.parents.contains(&v) || !self.from(v, now) && !self.from(now, v)) });
        if let Some(v) = own { self.side[l].now[p] = v; self.all[now as usize].seen[l] = false }
    }
    /// `l` has no such file and no record of one, and nothing was agreed since the other laptop got its version: as if it had never been here.
    pub fn unknown_here(&mut self, l: usize, p: usize) {
        let (now, there) = (self.side[l].now[p], self.side[1 - l].now[p]); if self.content(now) != 0 || self.from(there, now) { return }
        if let Some(v) = (0..now).rev().find(|&v| { let x = &self.all[v as usize]; x.path == p && x.content == 0 && x.seen == [true; 2] && self.from(now, v) && self.from(there, v) }) { self.side[l].now[p] = v; self.side[l].deleted[p].clear() }
    }
    /// The other laptop deleted it, and is back in a state from before that. `l` never had the file, and nothing was agreed since.
    pub fn not_told(&mut self, l: usize, p: usize) {
        let now = self.side[l].now[p]; if self.content(now) != 0 || self.all[now as usize].by != Some(1 - l) || self.from(self.side[1 - l].now[p], now) { return }
        if let Some(v) = (0..now).rev().find(|&v| { let x = &self.all[v as usize]; x.path == p && x.content == 0 && x.seen == [true; 2] && self.from(now, v) }) { self.side[l].now[p] = v }
    }
    /// l lost the memory of a deletion made by the other laptop: as if the file had never been there.
    pub fn forgot(&mut self, l: usize, p: usize) { let now = self.side[l].now[p]; if self.content(now) != 0 || self.all[now as usize].by == Some(l) { return } if let Some(v) = (0..now).find(|&v| { let x = &self.all[v as usize]; x.path == p && x.content == 0 && self.from(now, v) }) { let e = self.add(vec![now], 0, false, l, p); let x = &mut self.all[e as usize]; x.undoes = Some(v); x.loose = true; self.side[l].now[p] = e } }
    /// Old disk images took both laptops back to before they learned that they had the same: what was made since then was made from one file alone.
    pub fn unjoin(&mut self, v: u16, since: usize) { for x in &mut self.all[since..] { if !x.joined && x.by == Some(0) { let own = x.parents.first().copied(); x.parents.retain(|&q| q != v || Some(q) == own) } } }
    pub fn knows(&self) -> Vec<bool> { self.all.iter().map(|x| x.seen[0]).collect() }
    /// Laptop 0 offered version a as the same on both. Until the answer arrives it knows only what it knew before.
    pub fn unheard(&mut self, p: usize, a: u16, knew: &[bool]) { let now = self.side[0].now[p]; self.all[now as usize].seen[0] = knew.get(now as usize).is_some_and(|&k| k); self.heard(p, a) }
    pub fn heard(&mut self, p: usize, v: u16) { self.side[0].now[p] = v; self.all[v as usize].seen[0] = true }
    /// After a power cut, a return to the older text looks like a landing that was undone. Only the file's times would tell, and they are not modelled.
    pub fn same_as_undone(&mut self, l: usize, p: usize, base: u8) { let v = self.side[l].now[p]; let x = &mut self.all[v as usize]; if x.content == base && x.undoes.is_some() && x.by == Some(l) { x.loose = true } }
    /// After a power cut l shows what a durable batch was bringing anyway: no matter how it got there, it has landed.
    pub fn landed(&mut self, l: usize, p: usize, t: Tag) -> Option<Tag> { let (v, now) = (self.lift(t.0, 1 - l), self.side[l].now[p]); (v != now && self.content(v) == self.content(now) && !self.from(now, v)).then(|| { self.side[l].now[p] = v; self.all[v as usize].seen[l] = true; Tag(v) }) }
    /// The same for a deletion that a durable batch was bringing.
    pub fn landed_gone(&mut self, l: usize, p: usize) { let v = self.side[1 - l].now[p]; let now = self.side[l].now[p]; if self.content(v) == 0 && self.content(now) == 0 && !self.from(now, v) { self.side[l].now[p] = v; self.all[v as usize].seen[l] = true } }
    /// Everything since the last flush was lost.
    pub fn back(&mut self, l: usize, p: usize, v: u16) -> Option<Tag> { let v = self.lift(v, l); let now = self.side[l].now[p]; if let Some(t) = self.undone_choice(l, p, v) { return Some(t) } if v != now && ((v + 1..=now).any(|x| self.all[x as usize].path == p && self.all[x as usize].by == Some(l)) || self.all[v as usize].by == Some(l)) { self.excused[p] = true } self.side[l].now[p] = v;
        let x = (v + 1..self.all.len() as u16).rev().find(|&x| { let y = &self.all[x as usize]; y.path == p && y.by == Some(l) && !y.joined && y.content == self.content(v) })?;      // the same text as a later save that was lost: either
        let e = self.add(vec![x], self.content(v), false, l, p); self.all[e as usize].undoes = Some(v); self.all[e as usize].loose = true; self.side[l].now[p] = e; Some(Tag(e)) }
    /// A power cut took back the file of a decision, but not the decision.
    fn undone_choice(&mut self, l: usize, p: usize, v: u16) -> Option<Tag> { let now = self.side[l].now[p]; if !self.all[now as usize].joined || !self.from(now, v) || self.content(now) == self.content(v) { return None }
        let e = self.add(vec![now], self.content(v), false, l, p); self.all[e as usize].undoes = Some(v); self.all[e as usize].loose = true; self.excused[p] = true; self.side[l].now[p] = e; Some(Tag(e)) }
    /// The power went right after a person had answered, and took the answer: the version of w counts as it did before.
    /// The other laptop still knows the answer that keeps the version of w.
    pub fn still_answered(&mut self, w: usize, p: usize) { let (now, other) = (self.side[w].now[p], self.side[1 - w].now[p]); if let Some(v) = (0..self.all.len() as u16).rev().find(|&v| { let x = &self.all[v as usize]; x.path == p && x.joined && x.parents.contains(&now) && self.content(v) == self.content(now) && self.from(v, other) }) { self.side[w].now[p] = v; self.all[v as usize].seen[w] = true } }
    /// The question about the file of the other laptop was only shown there, and so was the answer. `w` has no such file and never heard of either.
    pub fn never_heard(&mut self, w: usize, p: usize) { let now = self.side[w].now[p]; let v = &self.all[now as usize]; if v.joined && v.content == 0 { self.unanswered(w, p); if self.side[w].now[p] != now { self.side[w].deleted[p].retain(|d| d.0 != now) } } }
    pub fn unanswered(&mut self, w: usize, p: usize) { let v = &self.all[self.side[w].now[p] as usize]; if v.joined && v.parents.len() == 2 && self.content(v.parents[0]) != self.content(v.parents[1]) { self.side[w].now[p] = v.parents[0]; self.excused[p] = true } }
    /// Syncia's own records and packs on l are gone: it can keep no promise made there.
    /// `l` was told of a version that is on neither laptop, and it was not `l` that lost it: the disk of `l` was set back too, and what is there now is from before, or was made since without it.
    pub fn only_there(&self, l: usize, p: usize) -> bool { self.side[l].promised[p].is_some_and(|v| !(0..2).any(|x| self.covers(self.side[x].now[p], v)) && { let now = self.side[l].now[p]; self.content(now) == 0 && now < v || self.all[now as usize].by == Some(l) && !self.from(now, v) }) }
    pub fn no_promise_for(&mut self, l: usize, p: usize) { self.side[l].promised[p] = None }
    pub fn no_promise(&mut self, l: usize) { let s = &mut self.side[l]; s.promised.iter_mut().for_each(|x| *x = None); s.deleted.iter_mut().for_each(|x| x.clear()) }
    /// The disk lost the file itself. That is damage, never a deletion that the other laptop may follow.
    pub fn vanished(&mut self, l: usize, p: usize, c: u8) { let t = self.garbage(l, p, c); self.side[l].now[p] = t.0; self.side[l].promised[p] = None; self.excused[p] = true }
    /// Both have met, and neither has the file: what the disk of l had lost was deleted on the other.
    pub fn gone_too(&mut self, l: usize, p: usize) { let v = self.side[1 - l].now[p]; if self.content(self.side[l].now[p]) >= GARBAGE && self.content(v) == 0 { self.side[l].now[p] = v; self.all[v as usize].seen[l] = true } }
    pub fn damaged(&self, l: usize, p: usize) -> bool { let v = &self.all[self.side[l].now[p] as usize]; v.content >= GARBAGE && !v.joined }
    pub fn garbage(&mut self, l: usize, p: usize, c: u8) -> Tag { Tag(self.add(vec![self.side[l].now[p]], c, false, l, p)) }
    /// From the third power cut on a deletion may also be undone. Contents still count.
    pub fn third_cut(&mut self) { self.third = true; self.excuse() }
    /// Disk images, lost records and shortened lists: from here on Syncia may ask more than strictly needed.
    pub fn excuse(&mut self) { self.excused.iter_mut().for_each(|e| *e = true) }
    /// After a power cut the disk decides what is there. `shown`: None is no file; `aside`: what Syncia had taken out; `removed`: a person deleted it.
    pub fn power_cut(&mut self, l: usize, p: usize, shown: Option<Tag>, aside: Option<Tag>, removed: bool) -> Option<Tag> {
        let now = self.side[l].now[p]; let mine = |v: u16| { let x = &self.all[v as usize]; x.by == Some(l) || x.joined && x.parents.iter().any(|&q| self.all[q as usize].by == Some(l)) }; let mut own = mine(now); if let Some(t) = shown { let t = self.lift(t.0, l); own |= mine(t) || (t + 1..self.all.len() as u16).any(|v| self.all[v as usize].path == p && self.all[v as usize].by == Some(l) && !self.all[v as usize].joined) } if self.open_edit[l][p] { self.excused[p] = true }
        match shown {
            Some(t) if self.content(t.0) == self.content(now) => { let v = self.lift(t.0, l); if v != now {                                  // the same content as before, but from an older save: nobody can tell which it is
                let e = self.add(vec![now], self.content(now), false, l, p); self.all[e as usize].undoes = Some(v); self.all[e as usize].loose = true; self.side[l].now[p] = e; return Some(Tag(e)) } }
            Some(t) => { let v = self.lift(t.0, l); if let Some(t) = self.undone_choice(l, p, v) { return Some(t) }
                if v != now { self.side[l].now[p] = v; if own { self.excused[p] = true } } }
            None if self.content(now) == 0 && (removed || aside.is_none()) => {}
            None => { let out = aside.map(|t| if self.content(t.0) >= GARBAGE && t.0 > now { now } else { self.lift(t.0, l) }).filter(|&t| self.from(now, t) || self.follows(now, t, l)); let gone = (0..self.all.len() as u16).rev().find(|&v| self.content(v) == 0 && self.all[v as usize].path == p && self.all[v as usize].seen[l]);
                let deleted = if self.content(now) == 0 { Some(now) } else { out.and_then(|o| (o + 1..now).rev().find(|&v| self.content(v) == 0 && self.all[v as usize].by == Some(l) && !self.all[v as usize].joined && self.from(now, v) && self.from(v, o))) };      // or a save after that deletion, which is undone as well
                if let (false, Some(now), Some(v)) = (removed, deleted, out) { if self.content(v) != 0 {      // a landing half undone, and with it perhaps the person's deletion after it: finishing it or leaving the file away are both right
                    let e = self.add(vec![now], 0, false, l, p); self.all[e as usize].undoes = Some(v); self.all[e as usize].loose = true; self.excused[p] = true; self.side[l].now[p] = e; return None } }
                if let Some(v) = if removed { gone } else { out.or(gone) } { if v != now { if own || self.all[v as usize].by == Some(l) || self.all[now as usize].by == Some(l) { self.excused[p] = true } self.side[l].now[p] = v } } }
        }
        None
    }

    // ---- what Syncia did, seen from outside
    /// A tag may be older than a meeting or decision that did not touch the content: take the newest act with the same content.
    fn lift(&self, mut t: u16, l: usize) -> u16 { while let Some(v) = (t + 1..self.all.len() as u16).find(|&v| { let x = &self.all[v as usize]; x.joined && x.seen[l] && x.parents.contains(&t) && x.content == self.content(t) }) { t = v } t }
    /// Called after every single step: laptop l shows this file. `kept`: the content that was there is still somewhere on l.
    pub fn sees(&mut self, l: usize, p: usize, t: Tag, kept: impl Fn(u8) -> bool) -> Result<(), String> {
        let now = self.side[l].now[p]; if t.0 == now || self.content(t.0) == self.content(now) { return Ok(()) }
        let v = self.lift(t.0, 1 - l); let (a, b) = (self.content(now), self.content(v));
        if b >= GARBAGE && self.all[v as usize].by == Some(l) { self.side[l].now[p] = v; return Ok(()) }
        if b >= GARBAGE && !self.all.iter().any(|x| x.path == p && x.joined && x.content == b) { return Err(format!("damaged content spread to laptop {l}, path {p}")) }
        if b != 0 { if let Some(&(d, _)) = self.side[l].deleted[p].iter().find(|&&(d, _)| self.from(d, v) && !self.from(v, d)) { return Err(format!("deleted file came back on laptop {l}, path {p}, though it knew of the deletion: content {b}, deletion v{d}")) } self.side[l].deleted[p].clear() }
        let damaged = a == 0 && self.all[now as usize].parents.first().is_some_and(|&q| self.content(q) >= GARBAGE);      // deleted a file that a power cut had damaged: the good version may come back
        let again = (0..now).any(|z| { let x = &self.all[z as usize]; x.path == p && (a != 0 || x.by.is_some()) && x.content == a && self.from(v, z) }) || b != 0 && (now + 1..self.all.len() as u16).any(|z| { let x = &self.all[z as usize]; x.path == p && x.content == b && x.seen[1 - l] && self.from(z, now) });      // what is replaced is the very text that the new one was made from, though perhaps saved a second time; or the new one was made again after this one
        let again = again || a == 0 && self.excused[p] && (self.third || !self.from(now, v));      // after a power cut or restore, a deletion may lose against a newer version from the other laptop: nothing is lost
        // a power cut took what came after that person had deleted or replaced this very version there, but Syncia had already read that they did
        let again = again || a != 0 && self.excused[p] && self.all[v as usize].by == Some(1 - l) && (now + 1..v).any(|x| { let y = &self.all[x as usize]; y.path == p && !y.joined && y.content == 0 && y.by == Some(1 - l) && y.parents.contains(&now) });
        if a < GARBAGE && !again && !(damaged && self.from(now, v)) && !self.follows(v, now, l) && !self.follows(t.0, now, l) { return Err(match (a, self.from(now, v)) { (0, true) => format!("deleted file came back on laptop {l}, path {p}: content {b}"), (_, true) => format!("laptop {l}, path {p} was set back from {a} to the older {b}"), _ => format!("laptop {l}, path {p}: {a} silently replaced by {b}, which was not made from it") }) }
        if a != 0 && a < GARBAGE && !kept(a) { return Err(format!("laptop {l}, path {p}: old version {a} was not kept")) }
        self.carry(l, p, now, v); self.side[l].now[p] = v; self.all[v as usize].seen[l] = true; Ok(())
    }
    /// v rightly takes the place of `now`, in which a person had already replaced the confirmed version: from here on v is the one that must not disappear.
    fn carry(&mut self, l: usize, p: usize, now: u16, v: u16) { if let Some(x) = self.side[l].promised[p] { if self.covers(now, x) && !self.covers(v, x) { self.side[l].promised[p] = Some(v) } } }
    /// Nothing is being swapped on l: a missing file now means a deletion.
    pub fn missing(&mut self, l: usize, p: usize, kept: impl Fn(u8) -> bool) -> Result<(), String> {
        let now = self.side[l].now[p]; let a = self.content(now); if a == 0 || a >= GARBAGE && !self.all[now as usize].joined { return Ok(()) }      // damage: `gone_too` decides when both have met
        if self.side[l].gone[p].is_some_and(|g| g == now || self.third && self.all[now as usize].by == Some(l) && self.from(now, g)) && a < GARBAGE && kept(a) { let e = self.add(vec![now], 0, false, l, p); self.side[l].now[p] = e; self.side[l].promised[p] = None; return Ok(()) }
        let gone = |&v: &u16| self.content(v) == 0 && (a < GARBAGE || v == self.side[1 - l].now[p]) && (self.all[v as usize].seen[1 - l] || self.all[v as usize].by == Some(l) && self.from(v, now)) && (self.follows(v, now, l) || (0..now).any(|z| { let x = &self.all[z as usize]; x.path == p && x.content == a && self.from(v, z) }) || a >= GARBAGE && self.follows(v, self.all[now as usize].parents[0], l));
        // The other laptop's disk may be older than its newest deletion: then an earlier one was told.
        let all = || (0..self.all.len() as u16).rev(); let there = self.side[1 - l].now[p];
        let Some(v) = all().filter(|&v| self.from(there, v)).find(gone).or_else(|| all().find(gone)) else { return if a >= GARBAGE { Ok(()) } else { Err(format!("laptop {l}, path {p}: {a} deleted, nobody deleted that version")) } };
        if a < GARBAGE && !kept(a) { return Err(format!("laptop {l}, path {p}: deleted version {a} was not kept")) }
        self.carry(l, p, now, v); self.side[l].now[p] = v; self.all[v as usize].seen[l] = true; let first = (0..=v).find(|&d| self.content(d) == 0 && self.from(d, now) && self.from(v, d)).unwrap_or(v); if self.all[first as usize].by == Some(1 - l) { self.side[l].deleted[p].push((first, a)) } Ok(())      // of several deletions nobody can tell which one arrived: the first
    }
    /// The deletions that l knows of, with what they deleted.
    pub fn deletions(&self, l: usize, p: usize) -> impl Iterator<Item = (u16, u8)> + '_ { self.side[l].deleted[p].iter().copied().filter(|&(_, c)| c != 0 && c < GARBAGE) }
    /// After a power cut on l only what the disk shows counts, if Syncia's records still speak of the file.
    pub fn after_cut(&mut self, l: usize, known: impl Fn(usize, u8) -> bool) { for p in 0..self.excused.len() { let now = self.side[l].now[p]; let x = &self.all[now as usize]; let sure = x.content == 0 && x.by == Some(l) && !x.joined && !x.loose; self.side[l].deleted[p].retain(|&(d, c)| sure && d == now && known(p, c)) } }
    /// The sender was told "the other laptop has it".
    pub fn promise(&mut self, l: usize, p: usize, t: Tag) { let (v, now) = (self.lift(t.0, 1 - l), self.side[l].now[p]); self.side[l].promised[p] = Some(if self.content(v) == self.content(now) { now } else { v }) }
    /// Remembers that both sides once had changes of their own: then a card is right until it is settled.
    pub fn notice(&mut self, p: usize, card: bool) {
        if card { for l in 0..2 { if self.side[l].promised[p].is_some_and(|v| (0..2).any(|x| self.covers(self.side[x].now[p], v))) { self.side[l].promised[p] = None } } }      // the person sees that version on the card
        let (a, b) = (self.side[0].now[p], self.side[1].now[p]); if !self.from(a, b) && !self.from(b, a) { self.both[p] = true }
        if card && a == b { self.excused[p] = true } }      // the question is over, and the next round would say so: a change before that keeps it
    pub fn now(&self, p: usize) -> (u16, u16) { (self.side[0].now[p], self.side[1].now[p]) }
    /// Both are connected and show the same content: from now on it is one version.
    pub fn same(&mut self, p: usize) { let (a, b) = self.now(p); self.join(p, a, b, [self.all.len(); 2]) }
    /// Each laptop compared its own when that many versions existed. What was made from either after that was made from both.
    pub fn join(&mut self, p: usize, a: u16, b: u16, each: [usize; 2]) {
        let since = each[0].min(each[1]); let gone: Vec<usize> = (since..self.all.len()).filter(|&x| self.all[x].by.is_some_and(|l| x < each[l] && self.side[l].now[p] != x as u16 && !self.from(self.side[l].now[p], x as u16))).collect();     // made before, on a disk that was restored since
        if a == b || self.content(a) != self.content(b) { return }
        let undone = |x: u16, y: u16, l: usize| self.local_undo(x, y, l);
        let common = self.all[a as usize].undoes.filter(|&z| self.local_undo(a, z, 0) && self.local_undo(b, z, 1));
        let v = if let Some(z) = common { z } else if undone(a, b, 0) { b } else if undone(b, a, 1) { a } else if self.from(a, b) { a } else if self.from(b, a) { b } else { self.add(vec![a, b], self.content(a), true, 0, p) };
        for x in since..self.all.len() { if x as u16 != v && !gone.contains(&x) && self.all[x].parents.iter().any(|&q| q == a || q == b) && !self.all[x].parents.contains(&v) { self.all[x].parents.push(v) } }
        for x in since as u16..self.all.len() as u16 { let y = &self.all[x as usize]; if x != v && !y.joined && y.undoes.is_none() && y.content == self.content(v) && self.from(x, v) { self.all[x as usize].undoes = Some(v) } }      // changed and put back while the answer was on its way
        for l in 0..2 { if let Some(x) = self.side[l].promised[p] { if (self.from(a, x) || self.from(b, x)) && !self.from(v, x) { self.side[l].promised[p] = Some(v) } } }      // what a person took back on purpose is not missing
        self.all[v as usize].seen = [true; 2]; for (l, was) in [a, b].into_iter().enumerate() { if self.side[l].now[p] == was { self.side[l].now[p] = v } }
    }
    pub fn matched(&mut self, r: usize, p: usize, sent: Tag, since: [usize; 2]) { let (s, h) = (self.lift(sent.0, 1 - r), self.side[r].now[p]); if r == 1 { self.join(p, s, h, since) } else { self.join(p, h, s, since) } }
    /// A question about this path was answered: what was confirmed before is settled.
    pub fn answered(&mut self, p: usize) { for s in &mut self.side { s.promised[p] = None } }
    pub fn count(&self) -> usize { self.all.len() }
    /// Both show a question, and it says that l has no such file.
    pub fn says_gone(&mut self, l: usize, p: usize) { self.side[l].gone[p] = Some(self.side[l].now[p]) }
    /// Both are connected, idle, and nothing was interrupted. `told`: this time there was something to tell each other. `noted`: Syncia on this laptop still has it in its list.
    pub fn met(&mut self, p: usize, card: bool, doubt: bool, told: bool, noted: impl Fn(usize, u8) -> bool, kept: impl Fn(usize, u8) -> bool) -> Result<(), String> {
        self.same(p); if told && !card && !doubt && (0..2).all(|l| self.content(self.side[l].now[p]) == 0) { let [x, y] = &mut self.side; for s in [&*x, &*y].map(|s| s.now[p]) { if self.all[s as usize].joined && !y.deleted[p].iter().any(|d| d.0 == s) { y.deleted[p].push((s, 0)) } } let (a, b) = (x.deleted[p].clone(), y.deleted[p].clone()); for (l, to, from) in [(1, x, b), (0, y, a)] { for d in from { if noted(l, d.1) && !to.deleted[p].contains(&d) { to.deleted[p].push(d) } } } }
        let (a, b) = (self.side[0].now[p], self.side[1].now[p]); let same = a == b;
        // Its sender's disk was set back since, and this laptop could not put it in place: it is in the history.
        for l in 0..2 { if self.excused[p] && !card && self.side[l].promised[p].is_some_and(|v| kept(l, self.content(v))) { self.side[l].promised[p] = None } }
        for l in 0..2 { if let Some(v) = self.side[l].promised[p] { let now = self.side[l].now[p]; let deleted = (v + 1..self.all.len() as u16).any(|x| { let y = &self.all[x as usize]; !y.joined && y.by.is_some() && (y.content == 0 && (y.seen == [true; 2] || y.by == Some(l)) && self.from(x, v) || (self.from(now, x) || y.content == 0 && y.by == Some(l)) && y.parents.iter().any(|&q| self.content(q) == self.content(v))) }); if !card && !deleted && self.content(self.side[l].now[p]) != self.content(v) && !self.covers(self.side[l].now[p], v) && !self.all[v as usize].undoes.is_some_and(|z| self.covers(now, z)) /* only the return to that older version was undone by a power cut */ { return Err(format!("laptop {l}, path {p}: confirmed version {} is gone without a word", self.content(v))) } } }
        if !card { self.both[p] = false }
        if same { for l in 0..2 { self.open_edit[l][p] = false } if !card && !doubt { self.excused[p] = false } }
        else if card && !self.spare && !self.excused[p] && !self.both[p] && (self.from(a, b) || self.from(b, a)) { return Err(format!("needless question about path {p}: one version was made from the other")) }
        Ok(())
    }
}
