//! The real core in a world that may do anything at any call, except break what is on the list `TRUST`. No fault is
//! described here: before every call the world may change the person's file, end the program, cut the power, drop, keep
//! or repeat messages, and every answer to the core may be any that the list allows. After a power cut the newest
//! operations are missing, or without `order` any of those that are not safe yet.
//! The judge knows no rule of Syncia: what a person saved, and nobody replaced, deleted or decided against, is at the
//! end on a laptop as the file, or in a question.
use crate::{hunt::Rng, sim::{hash, path, text, SIDES}};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use syncia_core::*;

/// Name, what is trusted. Without one of them the world may break it too.
pub const TRUST: &[(&str, &str)] = &[
    ("no-replace", "a rename never replaces a file"),
    ("flushed-twice", "what was flushed, and then flushed once more, survives a power cut"),
    ("order", "a power cut takes the newest changes of the disk, and none before them"),
    ("records-whole", "a commit of the database is there as a whole or not at all, and never without the one before"),
    ("batch-flushed", "a batch that was flushed is there after a power cut, as it was"),
    ("absent", "a file that is reported as missing is missing"),
    ("changed", "a file that was written looks different (size, times, number)"),
    ("read-true", "what is read is what the file has"),
    ("own-folder", "nobody else changes files in Syncia's own folder"),
    ("in-use", "a file is reported as open while a program can still write into it"),
    ("move-back", "a program that lets its open file be moved lets it be moved back"),
    ("damage", "a file is only called damaged if a power cut damaged it"),
    ("crash-known", "after a power cut the program is told that there was one"),
    ("new-number", "a random number never comes twice"),
    ("message-true", "a message arrives as it was sent, or not at all"),
];
#[derive(Clone, Copy, PartialEq, Eq, Debug)] struct Blob { c: u8, n: i64 }      // n: which write
impl Body for Blob { fn hash(&self) -> Hash { hash(self.c) } }
type Files = BTreeMap<At, Blob>;
#[derive(Clone, Debug)] enum Op { Write(At, Blob), Move(At, At), Remove(At) }
fn play(f: &mut Files, op: &Op) { match op { Op::Write(a, b) => { f.insert(a.clone(), *b); } Op::Move(a, b) => if let Some(x) = f.remove(a) { f.insert(b.clone(), x); }, Op::Remove(a) => { f.remove(a); } } }
/// The choices of the world. 0 is always "nothing special".
pub struct Fate { script: Vec<(u32, u32)>, at: u32, rng: Option<(Rng, usize)>, pub taken: Vec<(u32, u32, String)>, pub sizes: Vec<u32>, trace: bool }
impl Fate {
    fn choose(&mut self, n: u32, what: impl Fn(u32) -> String) -> u32 {
        if n < 2 { return 0 } let at = self.at; self.at += 1; self.sizes.push(n);
        let x = match &mut self.rng { Some((r, often)) => if r.below(*often) == 0 { r.below(n as usize) as u32 } else { 0 }, None => self.script.iter().find(|s| s.0 == at).map_or(0, |s| s.1 % n) };
        if x > 0 { self.taken.push((at, x, what(x))); if self.trace { println!("  -- {}", what(x)) } } x
    }
}
#[derive(Clone)] struct Laptop { files: Files, safe: Files, log: Vec<(Op, u8, u8)>, db: Vec<MemDb>, sure: usize, flushed: usize, packs: Vec<(Pack<Blob>, bool)>, lists: BTreeMap<u64, Vec<Path>>, held: Option<At>, crashed: bool, all: bool, events: bool, garbled: BTreeSet<u8>, hidden: bool, stuck: Option<bool> }
pub struct World { l: [Laptop; 2], engine: [Option<Engine>; 2], dead: [bool; 2], off: &'static str, pub fate: Fate, next: u128, fresh: u8, writes: i64, session: u64, cut: bool, calm: bool, old: Vec<(usize, u64, Msg<Blob>)>,
    /// What the judge knows: each saved version, and whether a person replaced, deleted or decided against it, or the disk never kept it.
    over: BTreeMap<u8, Vec<&'static str>>, 
    /// What replaced or deleted these was not safe on the disk yet when the power went: they may be back or not.
    maybe: BTreeSet<u8>,
    /// Whole disks, one before each synchronization, and what a person replaced on a laptop since the last complete one.
    images: [Vec<(Laptop, BTreeMap<u8, Vec<&'static str>>)>; 2], since: [BTreeSet<u8>; 2],
    /// Who changed files, and whether a power cut, a disk that went back or a question before gives a reason to ask.
    acted: [bool; 2], cuts: [u8; 2],
    /// A power cut or an old disk, and Syncia has not looked at everything since.
    unseen: [bool; 2], old_disk: [bool; 2], broke: bool, reason: bool, pub trace: bool, calls: u32 }
const BY: [&str; 2] = ["replaced or deleted by a person on laptop 0", "the same on laptop 1"];
struct Lap<'a> { w: &'a mut World, l: usize }
fn live() -> At { At::Live(path(0)) }
impl World {
    fn new(off: &'static str, start: bool, fate: Fate) -> Self {
        let b = Blob { c: 1, n: 0 }; let files: Files = if start { [(live(), b)].into() } else { Files::new() }; let mut db = MemDb::default();
        if start { let mut c = Change::default(); c.rows.insert(path(0), Row { seen: Some(Seen { sig: Some(sig(b)), hash: hash(1) }), agreed: Some(Some(hash(1))), ..Row::default() }); db.apply(c) }
        db.apply(Change { log: vec![LogOp::Pass(Id(0))], head: Head { point: Some(Id(0)), ..Default::default() }, ..Default::default() });
        let l = Laptop { safe: files.clone(), files, log: vec![], db: vec![db], sure: 0, flushed: 0, packs: vec![], lists: BTreeMap::new(), held: None, crashed: false, all: false, events: false, garbled: BTreeSet::new(), hidden: false, stuck: None };
        let trace = fate.trace; World { l: [l.clone(), l], engine: SIDES.map(|s| Some(Engine::new(s))), dead: [false; 2], off, fate, next: 1, fresh: 2, writes: 0, session: 0, cut: false, calm: false, old: vec![], over: if start { [(1, vec![])].into() } else { BTreeMap::new() }, maybe: BTreeSet::new(), images: [vec![], vec![]], since: Default::default(), acted: [false; 2], cuts: [0; 2], unseen: [false; 2], old_disk: [false; 2], broke: false, reason: false, trace, calls: 0 }
    }
    fn lies(&self, what: &str) -> bool { !self.calm && self.off.split('+').any(|x| x == what) }
    /// Without this guarantee the world may do that now.
    fn breaks(&mut self, trust: &'static str) -> bool { self.lies(trust) && self.fate.choose(2, |_| format!("broken: {trust}")) == 1 }
    fn live(&self, l: usize) -> u8 { if self.l[l].hidden { return 0 } self.l[l].files.get(&live()).map_or(0, |b| b.c) }
    fn log(&mut self, l: usize, op: Op) {
        let x = &mut self.l[l]; if let (Some(h), Op::Move(a, b)) = (&mut x.held, &op) { if h == a { *h = b.clone() } } if let (Some(h), Op::Remove(a)) = (&x.held, &op) { if h == a { x.held = None } }
        play(&mut x.files, &op); x.log.push((op, 0, 0)); x.events = true
    }
    /// A person or a program saves (`Some`) or deletes the file at `at`.
    fn act(&mut self, l: usize, at: At, new: bool) {
        let was = self.l[l].files.get(&at).map_or(0, |b| b.c); if !new && was == 0 { return }
        // Syncia moves the file aside for a moment while it lands another one: who saves then replaces that file
        let was = if was == 0 && at == live() { self.l[l].files.iter().find(|(a, _)| matches!(a, At::Old(..))).map_or(0, |x| x.1.c) } else { was };
        if was != 0 { self.over.entry(was).or_default().push(BY[l]); }
        self.acted[l] = true; if self.unseen[l] { self.maybe.insert(was); }      // after a power cut or a restore, before Syncia has looked: nobody could tell it what was here
         self.since[l].insert(was); let end = was; if new { let c = self.fresh; self.fresh += 1; self.writes += 1; let n = if self.lies("changed") && self.l[l].files.contains_key(&at) && self.breaks("changed") { self.l[l].files[&at].n } else { self.writes }; self.over.insert(c, vec![]); self.log(l, Op::Write(at, Blob { c, n })) } else { self.log(l, Op::Remove(at)) } self.l[l].log.last_mut().unwrap().2 = end;      // if a power cut undoes this, that version is there again
        if self.trace { println!("  -- laptop {l} has {:?} now", self.l[l].files) }
    }
    /// The power goes. Any set of what is not safe yet is missing.
    fn power(&mut self, l: usize) {
        self.reason = true; self.cuts[l] += 1; self.unseen[l] = true;
        let twice = !self.lies("flushed-twice"); let x = &mut self.l[l]; let mut open = vec![]; let mut f = x.safe.clone();
        for (op, _, ends) in std::mem::take(&mut x.log) { self.maybe.insert(ends); open.push((op, ends)) }
        if !twice && self.breaks("flushed-twice") { let x = &self.l[l]; f = x.files.clone(); f.retain(|a, _| !matches!(a, At::Live(_))); }      // the last landing is undone although it was flushed twice
        let k = open.len() as u32; let order = !self.lies("order");
        let how = self.fate.choose(if order { 1 + k } else { 2 + 2 * k }, |x| if order { format!("the last {x} of {k} operations were lost") } else if x == 1 { "nothing of the last operations was kept".into() } else if x < 2 + k { format!("only operation {} of the last {k} was lost", x - 2) } else { format!("only operation {} of the last {k} was kept", x - 2 - k) });
        let mut lost = BTreeSet::new(); let mut again = vec![];
        for (i, (op, ends)) in open.iter().enumerate() { let i = i as u32; let kept = if order { i + how < k } else { match how { 0 => true, 1 => false, x if x < 2 + k => x - 2 != i, x => x - 2 - k == i } };
            if kept { let mut op = op.clone(); if let Op::Write(a, b) = &mut op { if self.fate.choose(2, |_| "and its content was damaged".into()) == 1 { lost.insert(b.c); self.reason = true; again.push(*ends); let gone: Vec<u8> = self.over.keys().copied().collect(); self.maybe.extend(gone); if !matches!(a, At::Ready(_)) { b.c = 100 + self.fresh; self.fresh += 1; self.l[l].garbled.insert(b.c); } else { b.c = 99 } } } play(&mut f, &op) } else { again.push(*ends); if let Op::Write(_, b) = op { lost.insert(b.c); } } }
        let x = &mut self.l[l]; x.safe = f.clone(); x.files = f; x.held = None; x.events = false;
        for c in again { if self.l[l].files.get(&live()).is_some_and(|b| b.c == c) { if let Some(o) = self.over.get_mut(&c) { if let Some(i) = o.iter().position(|x| *x == BY[l]) { o.remove(i); } } } else { self.maybe.insert(c); } }
        for c in lost { if !self.somewhere(c) { if let Some(o) = self.over.get_mut(&c) { if o.is_empty() { o.push("never reached the disk") } } } }
        let n = (self.l[l].db.len() - self.l[l].sure) as u32; let back = self.fate.choose(n, |x| format!("the last {x} commits were lost")) as usize; let x = &mut self.l[l]; let keep = x.db.len() - 1 - back; x.db = vec![x.db[keep].clone()]; (x.sure, x.flushed) = (0, 0);
        if self.lies("records-whole") && self.breaks("records-whole") { let x = &mut self.l[l]; let mut c = Change { head: x.db[0].head.clone(), ..Change::default() }; c.rows.insert(path(0), Row::default()); x.db[0].apply(c) }
        let torn = self.breaks("batch-flushed"); let x = &mut self.l[l]; x.packs.retain(|p| p.1); if torn { x.packs.pop(); }
        self.dead[l] = true; self.engine[l] = None; self.l[l].crashed = true; self.l[l].all = true; self.answers()
    }
    /// A power cut or an old disk took the last answer: an earlier one, or the other laptop's, counts then.
    fn answers(&mut self) { for l in 0..2 { if let Some(k) = self.l[l].db.last().unwrap().row(&path(0)).choice { let c = self.live(if k == Keep::Mine { 1 - l } else { l }); if let Some(o) = self.over.get_mut(&c) { o.push("an earlier answer counts") } } } }
    /// The whole disk of a laptop goes back to an older image.
    fn image(&mut self) {
        for l in 0..2 { let x = self.l[l].clone(); self.images[l].push((x, self.over.clone())) } let n = self.images[0].len() as u32;
        let x = self.fate.choose(1 + 2 * n, |x| format!("laptop {}'s disk goes back to its state before synchronization {}", (x - 1) % 2, (x - 1) / 2 + 1)); if x == 0 { return }
        let l = (x as usize - 1) % 2; let had: Vec<u8> = self.l[l].files.values().map(|b| b.c).collect(); let (mut d, then) = self.images[l][(x as usize - 1) / 2].clone(); let db = d.db.pop().unwrap(); d.db = vec![db]; (d.sure, d.flushed) = (0, 0); d.log.clear(); d.safe = d.files.clone(); d.packs.iter_mut().for_each(|p| p.1 = true); d.held = None; d.all = true;
        self.l[l] = d; self.engine[l] = None; self.reason = true; self.unseen[l] = true; self.old_disk[l] = true;
        for (c, was) in then { let other = self.live(1 - l) == c; let now = self.over.get_mut(&c).unwrap();
            // The image may still have a deletion that a power cut undid since.
            if other { if was.contains(&BY[l]) && !now.contains(&BY[l]) { now.push(BY[l]) } continue }
            let (a, b) = (was.contains(&BY[l]), now.iter().position(|x| *x == BY[l])); if !was.is_empty() { for w in was { if !now.contains(&w) { now.push(w) } } } else if let (false, Some(i), true) = (a, b, self.l[l].files.get(&live()).is_some_and(|b| b.c == c)) { now.remove(i); } }
        self.answers(); self.broke = true; for c in had { if (0..2).all(|l| self.live(l) != c) { self.over.entry(c).or_default().push("only on the disk that went back") } } let s = std::mem::take(&mut self.since[l]); self.maybe.extend(s)
    }
    fn somewhere(&self, c: u8) -> bool { self.l.iter().any(|x| x.files.values().any(|b| b.c == c) || x.packs.iter().any(|p| p.0.items.iter().any(|i| text(i.version()) == c))) }
    /// Before every call of the core and every message.
    fn turn(&mut self, me: usize) -> Res<()> {
        if self.dead[me] { return Err(Stop) } self.calls += 1; if self.calls > 5000 { return Err(Stop) } if self.calm { return Ok(()) }
        let o = 1 - me; let own = self.lies("own-folder");
        match self.fate.choose(if own { 13 } else { 12 }, |x| ["", "a save here", "a deletion here", "a program opens the file here", "a program saves into the file that it has open", "a program closes the file", "the program ends", "the power goes here", "the power goes on the other laptop", "a save on the other laptop", "a deletion on the other laptop", "the connection breaks", "somebody deletes a file of Syncia's"][x as usize].to_string()) {
            1 => self.act(me, live(), true), 2 => self.act(me, live(), false), 3 => if self.live(me) != 0 { self.l[me].held = Some(live()); self.l[me].stuck = None }, 4 => if let Some(at) = self.l[me].held.clone() { self.act(me, at, true) }, 5 => self.l[me].held = None,
            6 => { self.dead[me] = true; self.engine[me] = None; self.l[me].all = true } 7 => { self.power(me); self.cut = true } 8 => { self.power(o); self.cut = true } 9 => self.act(o, live(), true), 10 => self.act(o, live(), false), 11 => self.cut = true,
            12 => if let Some(at) = self.l[me].files.keys().find(|a| matches!(a, At::Old(..) | At::Kept(_))).cloned() { self.log(me, Op::Remove(at)) },
            _ => {} }
        if self.dead[me] { Err(Stop) } else { Ok(()) }
    }
    fn with<T>(&mut self, l: usize, f: impl FnOnce(&mut Engine, &mut Lap) -> Res<T>) -> Option<T> {
        let mut e = self.engine[l].take()?; let r = f(&mut e, &mut Lap { w: self, l }); if !self.dead[l] { self.engine[l] = Some(e) } r.ok()
    }
    fn round(&mut self) -> Option<()> {
        self.dead = [false; 2]; self.cut = false; self.session += 1; let before = self.since.clone();
        for l in 0..2 { if self.engine[l].is_none() { let e = Engine::start(&mut Lap { w: self, l }, SIDES[l]).ok()?; self.engine[l] = Some(e); self.l[l].crashed = false } }
        let s = self.session; let mut todo = VecDeque::new(); for l in 0..2 { for m in self.with(l, |e, lap| e.begin(lap, s))? { todo.push_back((1 - l, s, m)) } self.unseen[l] = false; }
        while let Some((to, s, mut m)) = todo.pop_front() {
            if !self.calm { self.old.push((to, s, m.clone())) }
            if self.turn(1 - to).is_err() || self.cut { self.cut = false; return None }
            if !self.calm && !self.old.is_empty() { let k = self.old.len().min(4) as u32; let x = self.fate.choose(1 + k, |x| format!("an old message comes again, the last but {x}")); if x > 0 { let (to, s, m) = self.old[self.old.len() - x as usize].clone(); if s != self.session { self.with(to, |e, lap| e.receive_msg(lap, s, m)); } } }
            if self.lies("message-true") { if let Msg::Offer(b) = &mut m { if self.breaks("message-true") { for i in &mut b.items { i.base = i.new.as_ref().map(|b| b.hash()); i.new = None } } } }
            if self.trace { println!("  to {to}: {m:?}") }
            for m in self.with(to, |e, lap| e.receive_msg(lap, s, m))? { todo.push_back((1 - to, s, m)) }
        }
        for l in 0..2 { self.with(l, |e, lap| e.tidy(lap))?; } if self.live(0) == self.live(1) && (0..2).all(|l| self.l[l].db.last().unwrap().row(&path(0)).card.is_none()) { for l in 0..2 { self.since[l].retain(|c| !before[l].contains(c)) } } Some(())
    }
    /// A person answers a question on laptop l: this file stays, or that one.
    fn answer(&mut self, l: usize, mine: bool) { let (a, b) = (self.live(l), self.live(1 - l)); let shown = [0, 1].map(|l| self.l[l].db.last().unwrap().row(&path(0)).card.map(text)); if shown[l] != Some(b) || shown[1 - l] != Some(a) { return }
        let named: Vec<u8> = (0..2).flat_map(|l| self.l[l].db.last().unwrap().row(&path(0)).lost).collect::<Vec<Hash>>().into_iter().flat_map(|h| self.over.keys().copied().filter(move |&c| hash(c) == h).collect::<Vec<_>>()).collect();
        self.reason = true; self.with(l, |e, lap| e.choose(lap, &path(0), if mine { Keep::Mine } else { Keep::Theirs })); if self.l[l].db.last().unwrap().row(&path(0)).choice == Some(if mine { Keep::Mine } else { Keep::Theirs }) { for v in named { self.over.entry(v).or_default().push("the card named it"); } let (keep, c) = if mine { (a, b) } else { (b, a) }; if a == b { return } if (self.live(l), self.live(1 - l)) != (a, b) { self.maybe.extend([a, b]); for v in [a, b] { self.over.entry(v).or_default().push("it changed while a person clicked") } return }      // changed while the person clicked
            let other = self.l[1 - l].db.last().unwrap().row(&path(0)).choice; let differ = other.is_some_and(|k| (k == Keep::Mine) == mine);      // the other laptop's person said the opposite: both must be shown again. Known: not if a connection broke just before, then the first answer can be forgotten
            for v in [keep, c] { if v != 0 && (v == keep || differ && !self.broke) { self.over.insert(v, vec![]); } } if self.broke && differ && keep != 0 { self.over.entry(keep).or_default().push("the other answer counts") } if c != 0 && (!differ || self.broke) { self.over.entry(c).or_default().push("a person decided against it"); } } }
    /// The world is quiet from now on. What is wrong then?
    fn judge(&mut self) -> Option<String> {
        self.calm = true; for l in &mut self.l { l.held = None; l.all = true } let mut done = false; for _ in 0..4 { done = self.round().is_some() }
        let now = [self.live(0), self.live(1)]; let rows = [0, 1].map(|l| self.l[l].db.last().unwrap().row(&path(0))); let card = rows.iter().any(|r| r.card.is_some());
        if card && !self.reason && !self.off.contains("only-loss") && self.acted != [true; 2] { return Some("asks a question without a reason".into()) }
        if !done { return Some("never finishes".into()) } if now[0] != now[1] && !card { return Some(format!("the files differ, and nobody says so: {now:?}")) }
        // Known, and accepted: a save in the moment when recovery moves a damaged file aside, and recovery is interrupted before it is put back. It is in history then.
        let aside = |c: u8| (0..2).any(|l| self.cuts[l] > 0 && !self.l[l].garbled.is_empty() && self.l[l].files.iter().any(|(a, b)| matches!(a, At::Kept(_)) && b.c == c));
        for (&c, why) in &self.over { if !aside(c) && c < 98 && why.is_empty() && !now.contains(&c) && !(card && rows.iter().any(|r| r.lost.contains(&hash(c)))) {  return Some(format!("version {c} is gone without a word: the files are {now:?} now")) }
            if !self.off.contains("only-loss") && self.old_disk != [true; 2] && !card && now.contains(&c) && why.iter().any(|w| BY.contains(w)) && !self.maybe.contains(&c) { return Some(format!("version {c} is back, although it was {}", why.join(", "))) } } None
    }
}
fn sig(b: Blob) -> Sig { Sig { size: 0, modified: b.n, changed: b.n, file: 0 } }
impl Lap<'_> {
    /// Whether the program that has the file open lets it be moved: always or never, as `move-back` says.
    fn stuck(&mut self, from: &At) -> bool {
        if self.x().held.as_ref() != Some(from) { return false }
        let now = self.w.lies("move-back"); match self.x().stuck { Some(x) if !now => x, _ => { let x = self.w.fate.choose(2, |_| "the open file cannot be moved".into()) == 1; self.x().stuck = Some(x); x } }
    }
    fn x(&mut self) -> &mut Laptop { &mut self.w.l[self.l] } fn get(&mut self, at: &At) -> Option<Blob> { let b = self.x().files.get(at).copied()?; if self.x().hidden { return None } if self.w.breaks("absent") { self.x().hidden = true; self.x().events = true; return None } Some(b) } }
impl Disk for Lap<'_> {
    type Body = Blob;
    fn changes(&mut self) -> Res<Changes> { self.w.turn(self.l)?; let x = self.x(); let (all, some) = (std::mem::take(&mut x.all), std::mem::take(&mut x.events)); if all { let there = self.get(&live()).is_some(); return Ok(Changes::All(there.then(|| path(0)).into_iter().collect())) } Ok(Changes::Some(some.then(|| path(0)).into_iter().collect())) }
    fn stat(&mut self, at: &At) -> Res<Option<Sig>> { self.w.turn(self.l)?; Ok(self.get(at).map(sig)) }
    fn look(&mut self, at: &At) -> Res<Option<Seen>> { self.w.turn(self.l)?; let b = self.get(at); let old = b.is_some() && self.w.breaks("read-true"); Ok(b.map(|b| Seen { sig: Some(sig(b)), hash: hash(if old { 1 } else { b.c }) })) }
    fn read(&mut self, at: &At) -> Res<Option<Blob>> { self.w.turn(self.l)?; Ok(self.get(at)) }
    fn write(&mut self, at: &At, b: &Blob) -> Res<()> { self.w.turn(self.l)?; self.w.writes += 1; let n = self.w.writes; self.w.log(self.l, Op::Write(at.clone(), Blob { c: b.c, n })); Ok(()) }
    fn ready(&mut self, no: u64, paths: &[&Path]) -> Res<()> { self.w.turn(self.l)?; self.x().lists.insert(no, paths.iter().map(|p| (*p).clone()).collect()); self.w.log(self.l, Op::Write(At::Ready(no), Blob { c: 98, n: 0 })); Ok(()) }
    fn ready_paths(&mut self, no: u64) -> Res<Vec<Path>> { let x = self.x(); Ok(if x.files.get(&At::Ready(no)).is_some_and(|b| b.c == 98) { x.lists[&no].clone() } else { vec![] }) }
    fn rename(&mut self, from: &At, to: &At) -> Res<Moved> {
        self.w.turn(self.l)?; if self.stuck(from) { return Ok(Moved::Busy) }
        if self.x().files.contains_key(to) && !self.w.breaks("no-replace") { return Ok(Moved::No) } let Some(b) = self.x().files.get(from).copied() else { return Ok(Moved::No) }; self.w.log(self.l, Op::Move(from.clone(), to.clone())); Ok(Moved::Done(Some(sig(b)))) }
    fn remove(&mut self, at: &At) -> Res<()> { self.w.turn(self.l)?; self.w.log(self.l, Op::Remove(at.clone())); Ok(()) }
    fn keep(&mut self, from: &At, _: Option<&Path>) -> Res<Option<At>> { self.w.turn(self.l)?; if !self.x().files.contains_key(from) || self.stuck(from) { return Ok(None) } let x = self.x(); let n = (0..).find(|n| !x.files.contains_key(&At::Kept(*n)) && !x.safe.contains_key(&At::Kept(*n))).unwrap(); self.w.log(self.l, Op::Move(from.clone(), At::Kept(n))); Ok(Some(At::Kept(n))) }
    fn in_use(&mut self, at: &At) -> Res<bool> { self.w.turn(self.l)?; Ok(self.x().held.as_ref() == Some(at) && !self.w.breaks("in-use") || self.w.fate.choose(if self.w.calm { 1 } else { 2 }, |_| "a file is called open".into()) == 1) }
    fn damaged(&mut self, at: &At, _: &Blob) -> Res<bool> { let x = self.x(); let bad = x.files.get(at).is_some_and(|b| x.garbled.contains(&b.c)); Ok(bad && self.w.fate.choose(2, |_| "the damage cannot be seen".into()) == 0 || !bad && self.w.breaks("damage")) }
    fn leftovers(&mut self) -> Res<Vec<At>> { Ok(self.x().files.keys().filter(|a| !matches!(a, At::Live(_) | At::Kept(_))).cloned().collect()) }
    fn flush(&mut self) -> Res<()> { self.w.turn(self.l)?; for x in &mut self.x().log { x.1 = 1 } Ok(()) }
    fn harden(&mut self) -> Res<()> { self.w.turn(self.l)?; let x = self.x(); let log = std::mem::take(&mut x.log); for (op, level, ends) in log { if level > 0 { play(&mut x.safe, &op) } else { x.log.push((op, 0, ends)) } } x.sure = x.flushed; Ok(()) }
    fn packs(&mut self) -> Vec<u64> { self.x().packs.iter().map(|p| p.0.no).collect() }
    fn pack(&mut self, no: u64) -> Option<Pack<Blob>> { self.x().packs.iter().find(|p| p.0.no == no).map(|p| p.0.clone()) }
    fn add_pack(&mut self, pack: Pack<Blob>) -> Res<()> { self.w.turn(self.l)?; self.x().packs.push((pack, false)); Ok(()) }
    fn flush_packs(&mut self) -> Res<()> { self.w.turn(self.l)?; self.x().packs.iter_mut().for_each(|p| p.1 = true); Ok(()) }
    fn drop_packs(&mut self, no: u64) -> Res<()> { self.x().packs.retain(|p| p.0.no > no); Ok(()) }
}
impl Store for Lap<'_> {
    fn head(&self) -> Head { self.w.l[self.l].db.last().unwrap().head.clone() }
    fn row(&self, p: &Path) -> Row { self.w.l[self.l].db.last().unwrap().row(p) }
    fn rows(&self) -> Vec<(Path, Row)> { self.w.l[self.l].db.last().unwrap().rows() }
    fn open_rows(&self) -> Vec<(Path, Row)> { self.w.l[self.l].db.last().unwrap().open_rows() }
    fn had(&self, p: &Path, h: &Hash) -> bool { self.w.l[self.l].db.last().unwrap().had(p, h) }
    fn past(&self) -> Vec<Past> { self.w.l[self.l].db.last().unwrap().past().cloned().collect() }
    fn untold(&self, again: Option<Id>) -> Vec<Past> { self.w.l[self.l].db.last().unwrap().untold(again) }
    fn points(&self) -> Vec<Id> { self.w.l[self.l].db.last().unwrap().points().collect() }
    fn commit(&mut self, c: Change) -> Res<()> { self.w.turn(self.l)?; let x = self.x(); let mut d = x.db.last().unwrap().clone(); d.apply(c); x.db.push(d); Ok(()) }
    fn flush_records(&mut self) -> Res<()> { self.w.turn(self.l)?; let x = self.x(); x.flushed = x.db.len() - 1; Ok(()) }
}
impl Env for Lap<'_> {
    fn random(&mut self) -> Id { if self.w.next > 1 && self.w.breaks("new-number") { return Id(self.w.next - 1) } self.w.next += 1; Id(self.w.next - 1) }
    fn crashed(&self) -> bool { self.w.l[self.l].crashed && !self.w.lies("crash-known") }
}
/// What people do between the synchronizations.
const STORIES: &[(bool, &str)] = &[(true, "a."), (true, "a.a."), (true, "x."), (true, "a.x."), (false, "a."), (false, "a.x."), (true, "aA."), (true, "aA.m."), (true, "aA.t."), (true, "aX.m."), (true, "b.a."), (true, "a.b."), (true, "xA.t.")];
/// a, A: a save on laptop 0, 1. x, X: a deletion. b: a save on laptop 1. m, t: the answer to a question. A dot: they synchronize.
fn story(w: &mut World, acts: &str) -> Option<String> {
    for c in acts.chars() { match c { 'a' => w.act(0, live(), true), 'A' | 'b' => w.act(1, live(), true), 'x' => w.act(0, live(), false), 'X' => w.act(1, live(), false), 'm' => w.answer(0, true), 't' => w.answer(0, false), 'M' => w.answer(1, true), 'T' => w.answer(1, false), _ => { w.image(); if w.trace { println!("synchronize {:?}", [w.live(0), w.live(1)]) } w.broke |= w.round().is_none(); } } } w.judge()
}
pub struct Found { pub story: String, pub choices: Vec<(u32, u32, String)>, pub why: String }
/// A story as text: `+` if both laptops have the file at first, then what people do.
fn play_one(off: &'static str, s: &str, fate: Fate) -> (Option<String>, Fate) { let mut w = World::new(off, s.starts_with('+'), fate); let why = story(&mut w, s.trim_start_matches(['+', '-'])); (why, w.fate) }
fn fate(script: Vec<(u32, u32)>, rng: Option<(Rng, usize)>, trace: bool) -> Fate { Fate { script, at: 0, rng, taken: vec![], sizes: vec![], trace } }
/// Every story with up to `most` choices of the world other than "nothing", complete.
pub fn every(off: &'static str, bug: &'static str, most: usize, i: usize, n: usize, runs: &mut u64) -> Option<Found> {
    syncia_core::plant(bug); let mut turn = 0;
    for (start, acts) in STORIES { let s = &format!("{}{acts}", if *start { '+' } else { '-' }); let mut todo = vec![vec![]];
        while let Some(script) = todo.pop() { let from = script.last().map_or(0, |x: &(u32, u32)| x.0 + 1); let deep = script.len(); let (why, f) = play_one(off, s, fate(script.clone(), None, false)); *runs += 1;
            if let Some(why) = why { return Some(Found { story: s.clone(), choices: f.taken, why }) }
            if deep < most { for at in from..f.sizes.len() as u32 { for x in 1..f.sizes[at as usize] { if deep == 0 { turn += 1; if turn % n != i { continue } } let mut t = script.clone(); t.push((at, x)); todo.push(t) } } } } }
    None
}
/// Random stories and choices, then made small.
pub fn some(off: &'static str, bug: &'static str, seed: u64, runs: u64, count: &mut u64) -> Option<Found> {
    syncia_core::plant(bug);
    for k in 0..runs { *count += 1; let mut r = Rng::new(seed.wrapping_mul(1_000_003) + k); let mut s = String::from(if r.below(4) > 0 { '+' } else { '-' }); for _ in 0..1 + r.below(5) { for _ in 0..r.below(3) { s.push(['a', 'A', 'x', 'X', 'a', 'A', 'm', 't', 'M', 'T'][r.below(10)]) } s.push('.') }
        let often = 12 + r.below(80); let (why, f) = play_one(off, &s, fate(vec![], Some((r, often)), false));
        if why.is_some() { let mut script: Vec<(u32, u32)> = f.taken.iter().map(|t| (t.0, t.1)).collect(); let mut i = 0;
            while i < script.len() { let mut t = script.clone(); t.remove(i); if play_one(off, &s, fate(t.clone(), None, false)).0.is_some() { script = t; i = 0 } else { i += 1 } }
            let (why, f) = play_one(off, &s, fate(script, None, false)); return Some(Found { story: s, choices: f.taken, why: why.unwrap() }) } }
    None
}
pub fn show(off: &'static str, bug: &'static str, s: &str, script: Vec<(u32, u32)>) { syncia_core::plant(bug); println!("{s}"); println!("{:?}", play_one(off, s, fate(script, None, true)).0) }
