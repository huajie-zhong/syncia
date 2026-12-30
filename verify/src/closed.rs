//! Every state that one file and two laptops can ever get into, with the core that ships.
//!
//! From each state that was found, everything is tried that the core, a person, a crash or a power cut can do next,
//! before every single call of the core. The search is over when nothing new comes: then it holds for any number of
//! saves, synchronizations and faults, not only for those that somebody tried. That works because the core only
//! compares names: a state with other versions, checkpoints and batch numbers in the same places is the same state
//! (`core/src/names.rs`), and an old version or checkpoint that nothing else speaks of is as good as any other.
//!
//! What a flush does here is what `verify/proof/files.rs` proves about the code that does it: the files that this run
//! wrote or moved, or was told of, are on the disk. The content of others may not be.
use crate::{follow::{self, State}, sim::{hash, path, text, SIDES}};
use std::{cell::{Cell, RefCell}, collections::{BTreeMap, BTreeSet, VecDeque}, hash::{BuildHasherDefault, Hash as _, Hasher}, sync::{Arc, Condvar, Mutex}};
pub mod any;
type HashMap<K, V> = std::collections::HashMap<K, V, BuildHasherDefault<Mix>>;
type HashSet<K> = std::collections::HashSet<K, BuildHasherDefault<Mix>>;
use syncia_core::{names::{Each, Name, Names}, *};

/// A quick hash of 128 bits.
#[derive(Default)]
struct Mix(u64, u64);
impl Mix {
    fn add(&mut self, x: u64) {
        let m = ((self.0 ^ x) as u128).wrapping_mul(0x9e37_79b9_7f4a_7c15_f39c_c060_5ced_c835);
        self.1 = (self.1 ^ (m >> 64) as u64 ^ x).wrapping_mul(0xd6e8_feb8_6659_fd93).rotate_left(29);
        self.0 = (m as u64).rotate_left(23) ^ self.1
    }
}
impl Hasher for Mix {
    fn write(&mut self, b: &[u8]) { for c in b.chunks(8) { let mut x = [0; 8]; x[..c.len()].copy_from_slice(c); self.add(u64::from_le_bytes(x) ^ (c.len() as u64) << 56) } }
    fn write_u8(&mut self, x: u8) { self.add(x as u64) }
    fn write_u32(&mut self, x: u32) { self.add(x as u64) }
    fn write_u64(&mut self, x: u64) { self.add(x) }
    fn write_usize(&mut self, x: usize) { self.add(x as u64) }
    fn write_isize(&mut self, x: isize) { self.add(x as u64) }
    fn finish(&self) -> u64 { let x = (self.0 ^ self.1 >> 31).wrapping_mul(0xbf58_476d_1ce4_e5b9); x ^ x >> 30 }
}
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct Blob(u8);
impl Body for Blob {
    fn hash(&self) -> Hash {
        hash(self.0)
    }
}
impl Names for Blob {
    fn names(&mut self, f: Each) {
        let mut h = hash(self.0);
        f(Name::Version(&mut h));
        self.0 = text(Some(h))
    }
}
/// A file: its content, which write it was, whether the content is on the disk, and whether a power cut damaged it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct File { c: u8, n: i64, firm: bool, bad: bool }
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
enum Op { Put(At, File), Move(At, At), Remove(At) }
type Files = BTreeMap<At, File>;
fn play(f: &mut Files, op: &Op) {
    match op {
        Op::Put(a, x) => drop(f.insert(a.clone(), *x)),
        Op::Move(a, b) => if let Some(x) = f.remove(a) { f.insert(b.clone(), x); },
        Op::Remove(a) => drop(f.remove(a)),
    }
}
const DEAD: u8 = 255;    // an old version that nothing but the lists of old versions speaks of
/// The content of `Ready`: only this file, one of the others and this one, only others, this one and others.
const LISTS: [u8; 4] = [1, 253, 252, 251];
const LAST: u8 = 250;
const OTHER: u8 = 254;   // whatever is in any other file
/// Has this version a name that means nothing?
fn named(h: &Hash) -> bool { (2..=LAST).contains(&text(Some(*h))) }
/// Two of the others: one comes before this file, one after it.
fn others() -> [Path; 2] { [Path::new(b"!"), Path::new(b"~")] }
fn live() -> At { At::Live(path(0)) }
fn sig(n: i64) -> Sig { Sig { size: 1, modified: n, changed: n, file: 0 } }

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Laptop {
    files: Files,
    /// The names on the disk, and what came after: with `true`, flushed once, which NTFS can still lose.
    safe: Files,
    log: Vec<(Op, bool)>,
    /// What the next flush includes.
    todo: BTreeSet<At>,
    /// Commits, the oldest is safe, and how many of the others were flushed once.
    db: Vec<MemDb>,
    flushed: usize,
    packs: Vec<(Pack<Blob>, bool)>,
    crashed: bool,
    all: bool,
    event: bool,
    /// The file that a program has open, wherever Syncia moves it, and what Syncia learns: it cannot be moved, it can, or it can and Syncia has overlooked once that it is open.
    held: Option<(At, u8)>,
    /// A checkpoint that all lists had left one of them alone: then this search has merged too much.
    odd: bool,
}
/// What the judge knows of a version.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Is {
    /// Just saved on this laptop: a power cut may take it. `true`: a text that was there before, so that a copy on the other laptop says nothing.
    Fresh(usize, bool),
    /// It was on a disk, and nobody replaced, deleted or decided against it.
    Owed,
    /// Replaced, deleted or decided against: a copy may go.
    Over,
    /// Just deleted on this laptop: a power cut may bring it back.
    Leaving(usize),
    /// Deleted for good: it must not come back.
    Dead,
    /// What a power cut left of a file on this laptop.
    Junk(usize),
}
/// What `follow` has to remember, to compare a step with the rules: who offered what in which state, and what became of it.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Sent { id: Id, by: usize, before: State, said: String, done: Option<State>, late: bool }
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
struct Before { sent: Vec<Sent>, status: [Option<State>; 2], /** What each was since the round began. */ recent: [Vec<State>; 2] }
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct World { may: May, /** The file of a laptop that is off can be anything: `any`. */ any: bool, /** New names begin here during a step: what the core holds in its hands then is in none of the places where names are looked for. */ from: (u8, i64, u128), left: u8, /** So many rounds begin before the next fault. */ tired: u8, /** So often a program may still open the file or save into it in this round. */ hands: u8, /** Both laptops, and an old state of one disk. */ l: Vec<Laptop>, engine: [Option<Engine>; 2], wire: [VecDeque<Msg<Blob>>; 2], is: BTreeMap<u8, Is>, /** The first was made from the second. */ made: BTreeSet<(u8, u8)>, /** A power cut, and the two have not come to rest since: one question too many is fair. */ shaken: bool, before: Option<Box<Before>> }

/// What may happen, on each laptop.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct May { pub save: [bool; 2], pub stop: [bool; 2], pub cut: [bool; 2], pub damage: bool, pub during: bool, /** A person answers questions. */ pub answer: bool, /** There are any number of other files, and what the core learns about them is anything that it could be. */ pub others: bool, /** Every step is written down for `proof/compare.py`. */ pub follow: bool, /** The list of old versions is emptied. */ pub forget: bool, /** Programs that keep the file open. */ pub open: [bool; 2], /** This laptop's disk may be put back to any earlier state. */ pub old: Option<usize>, /** This one may lose its records. */ pub lose: Option<usize>, /** Saves, breaks, stops and power cuts from one round to the next. */ /** So many rounds without a fault come after one with a fault; 0: a fault takes the place of a save. */ pub gap: u8, pub each: u8 }
pub const KINDS: &[(&str, May)] = &[
    ("calm", May { save: [true; 2], stop: [false; 2], cut: [false; 2], damage: false, during: false, answer: true, others: false, follow: false, forget: false, open: [false; 2], old: None, lose: None, gap: 0, each: 1 }),
    ("stop", May { save: [true; 2], stop: [true, false], cut: [false; 2], damage: false, during: false, answer: true, others: false, follow: false, forget: false, open: [false; 2], old: None, lose: None, gap: 0, each: 1 }),
    ("cut", May { save: [true; 2], stop: [true, false], cut: [true, false], damage: false, during: false, answer: true, others: false, follow: false, forget: false, open: [false; 2], old: None, lose: None, gap: 0, each: 1 }),
    ("damage", May { save: [true; 2], stop: [true, false], cut: [true, false], damage: true, during: false, answer: true, others: false, follow: false, forget: false, open: [false; 2], old: None, lose: None, gap: 0, each: 1 }),
    ("during", May { save: [true; 2], stop: [true, false], cut: [true, false], damage: false, during: true, answer: true, others: false, follow: false, forget: false, open: [false; 2], old: None, lose: None, gap: 0, each: 1 }),
    ("both", May { save: [true; 2], stop: [true; 2], cut: [true; 2], damage: false, during: false, answer: true, others: false, follow: false, forget: false, open: [false; 2], old: None, lose: None, gap: 0, each: 1 }),
    ("all", May { save: [true; 2], stop: [true; 2], cut: [true; 2], damage: true, during: true, answer: true, others: false, follow: false, forget: false, open: [false; 2], old: None, lose: None, gap: 0, each: 1 }),
];

/// `cut`: all that can go wrong with the leader, `cut1`: with the follower.
pub fn kind(name: &str) -> May {
    let mut may = KINDS.iter().find(|k| k.0 == name.trim_end_matches('1')).expect("calm, stop, cut, damage, during, both or all").1;
    if name.ends_with('1') { may.stop.swap(0, 1); may.cut.swap(0, 1) }
    may
}
impl World {
    fn new(may: May) -> Self {
        let file = File { c: 2, n: 1, firm: true, bad: false };
        let mut db = MemDb::default();
        let mut c = Change { log: vec![LogOp::Pass(Id(1))], head: Head { point: Some(Id(1)), ..Head::default() }, ..Change::default() };
        c.rows.insert(path(0), Row { seen: Some(Seen { sig: Some(sig(1)), hash: hash(2) }), agreed: Some(Some(hash(2))), ..Row::default() });
        db.apply(c);
        let files: Files = [(live(), file)].into();
        let l = Laptop { safe: files.clone(), files, log: vec![], todo: BTreeSet::new(), db: vec![db], flushed: 0, packs: vec![], crashed: false, all: false, event: false, held: None, odd: false };
        World { may, any: false, from: (2, 1, 1), left: may.each, tired: 0, hands: 0, l: vec![l.clone(), l], engine: SIDES.map(|s| Some(Engine::new(s))), wire: [VecDeque::new(), VecDeque::new()], is: [(2, Is::Owed)].into(), made: BTreeSet::new(), shaken: false, before: may.follow.then(Default::default) }
    }
    fn live(&self, l: usize) -> u8 { self.l[l].files.get(&live()).map_or(0, |f| f.c) }
    fn row(&self, l: usize) -> Row { self.l[l].db.last().unwrap().row(&path(0)) }

    /// All names but the batch numbers in the names of files; without `past`, not what is in the lists of old versions.
    fn all_names(&mut self, past: bool, f: Each) {
        for x in &mut self.l {
            for y in x.files.values_mut().chain(x.safe.values_mut()) { y.names(f) }
            for (op, _) in &mut x.log { if let Op::Put(_, y) = op { y.names(f) } }
            for p in &mut x.packs { p.0.names(f) }
            for db in &mut x.db { if past { db.names(f) } else { db.names_now(f) } }
        }
        for e in self.engine.iter_mut().flatten() { e.names(f) }
        for m in self.wire.iter_mut().flatten() { m.names(f) }
        if let Some(b) = &mut self.before { for x in &mut b.sent { x.id.names(f); x.before.names(f); if let Some(s) = &mut x.done { s.names(f) } } for s in b.status.iter_mut().flatten().chain(b.recent.iter_mut().flatten()) { s.names(f) } }
    }
    /// What a person did to the file and did over again before any of it was on the disk: a power cut brings back one of these
    /// states. Of those with a text that nothing else speaks of one is enough, and one without the file.
    fn saved_over(&mut self, l: usize) {
        let own = |o: &(Op, bool)| matches!(&o.0, Op::Put(a, _) | Op::Remove(a) if *a == live());
        if !self.l[l].log.windows(3).any(|w| w.iter().all(own)) { return }
        let log = std::mem::take(&mut self.l[l].log);
        let mut named = HashSet::default(); self.all_names(true, &mut |n| if let Name::Version(h) = n { named.insert(*h); });
        let engine = format!("{:?}", self.engine[l]); let db = &self.l[l].db; let is = &self.is;
        let same = |n: i64| db.iter().any(|d| d.row(&path(0)).seen.is_some_and(|s| s.sig.is_some_and(|s| s.modified == n))) || engine.contains(&format!("modified: {n},"));
        // What a power cut would bring back: `None`, no file; a 0 for a text or a time that means nothing.
        let what = |op: &Op| match op { Op::Put(_, f) => Some((if named.contains(&hash(f.c)) || !matches!(is.get(&f.c), None | Some(Is::Over | Is::Leaving(_))) { f.c } else { 0 }, if same(f.n) { f.n } else { 0 }, f.firm, f.bad)), _ => None };
        let mut out: Vec<(Op, bool)> = vec![]; let mut gone = vec![]; let mut later: Vec<Option<(u8, i64, bool, bool)>> = vec![]; let mut last: Option<bool> = None;
        for o in log.into_iter().rev() {
            if !own(&o) || last != Some(o.1) { later.clear() }
            last = own(&o).then_some(o.1);
            if last.is_some() { let w = what(&o.0); if later.contains(&w) { if let Op::Put(_, f) = o.0 { gone.push(f.c) } continue } later.push(w) }
            out.push(o)
        }
        out.reverse(); self.l[l].log = out;
        let left = self.contents(); for c in gone { if !left.contains(&c) { self.is.remove(&c); } }
    }
    /// Forgets what can make no difference any more, and names everything in the order in which it is found.
    fn plain(mut self) -> Self {
        self.is.retain(|_, i| *i != Is::Over);
        if self.quiet() { self.hang_up() }
        for l in 0..2 { self.saved_over(l) }
        if self.may.others {
            // What one laptop says of the others the other one hears anyway: it is anything.
            let this = path(0); for m in self.wire.iter_mut().flatten() { if let Msg::Status(s) = m { s.lines.retain(|x| x.0 == this) } }
            self.all_names(false, &mut |n| match n { Name::Odd(o) => o.retain(|p| *p == this), Name::Past(all) => all.retain(|p| p.0 == this), Name::Last(x) => { if let Some(x) = x { if x.1 != this { x.1 = Path::new(if x.1 < this { b"" } else { b"1" }) } } if x.as_ref().is_some_and(|x| !x.0 && x.1.bytes().is_empty()) { *x = None } } _ => {} });
            let one = others()[0].clone(); let other = |p: &Path| *p != this;
            let offer = |o: &mut Offer| { for n in &mut o.notes { let (Note::Same { path, .. } | Note::Ask { path, .. } | Note::Decided { path, .. }) = &*n; if *path != this { *n = Note::Same { path: one.clone(), version: None } } } for x in &mut o.puts { if x.path != this { x.path = one.clone() } } };
            let open = |o: &mut Option<Open>| if let Some(o) = o { for x in &mut o.puts { if x.0 != this { x.0 = one.clone() } } };
            for m in self.wire.iter_mut().flatten() { match m {
                Msg::Hello(h) => open(&mut h.open),
                Msg::Offer(b) => { offer(&mut b.offer); for i in &mut b.items { if other(&i.path) { i.path = one.clone() } } }
                Msg::Answer(a) => for x in &mut a.got { if other(&x.0) { *x = (one.clone(), Got::Later) } }
                _ => {}
            } }
            for x in &mut self.l { for d in &mut x.db { if let Some(o) = &mut d.head.offer { offer(o) } } let db = &x.db; for (p, _) in &mut x.packs { for i in &mut p.items { if other(&i.path) { i.path = one.clone() } }
                // Recorded, so nothing of the others can keep it from being recorded any more.
                if db.iter().all(|d| d.points().any(|i| i == p.id)) { for i in &mut p.items { if other(&i.path) { (i.base, i.new, i.refused) = (None, None, true) } } } } }
        }
        if let Some(mut b) = self.before.take() {
            if self.quiet() { b.status = [None, None]; b.recent = Default::default() }
            // Somebody may still receive it or read the answer.
            b.sent.retain(|s| self.l[s.by].db.iter().any(|d| d.head.offer.as_ref().is_some_and(|o| o.id == s.id)) || self.l[1 - s.by].packs.iter().any(|(p, _)| p.id == s.id && self.l[1 - s.by].db.iter().any(|d| !d.points().any(|i| i == s.id)))
                || self.wire.iter().flatten().any(|m| match m { Msg::Offer(b) => b.offer.id == s.id, Msg::Answer(a) => a.id == s.id, _ => false }));
            self.before = Some(b)
        }
        let rows = [self.row(0), self.row(1)]; let head = |l: usize| self.l[l].db.last().unwrap().head.clone();
        if self.shaken && self.quiet() && self.engine.iter().all(|e| e.is_some()) && self.l[..2].iter().all(|x| x.db.len() == 1 && x.log.is_empty() && x.db[0].untold(None).is_empty()) && head(0).point == head(1).point && (0..2).all(|l| head(l).offer.is_none() && !rows[l].open() && text(rows[l].here()) == self.live(l)) { self.shaken = false }
        for l in 0..2 {
            let x = &mut self.l[l];
            // In history for good: only whether a version is still somewhere counts, and that is asked before this.
            let moved: BTreeSet<At> = x.log.iter().flat_map(|(op, _)| match op { Op::Put(a, _) | Op::Remove(a) => vec![a.clone()], Op::Move(a, b) => vec![a.clone(), b.clone()] }).collect();
            let is = &self.is;
            let held = x.held.as_ref().map(|h| h.0.clone());
            let gone = |a: &At, f: &File| matches!(a, At::Kept(_)) && held.as_ref() != Some(a) && !moved.contains(a) && (f.bad || is.get(&f.c) != Some(&Is::Owed));
            x.files.retain(|a, f| !gone(a, f));
            x.safe.retain(|a, f| !gone(a, f));
            // Old files of batches that were given up, with versions that are in the list: each of them only waits for its turn
            // to go to history, on its own. However many there are, one is enough.
            let low = x.db.iter().map(|d| d.head.released).min().unwrap();
            let number = |a: &At| if let At::New(no, _) | At::Old(no, _) | At::Ready(no) = a { Some(*no) } else { None };
            let mut waiting: BTreeSet<u64> = x.files.keys().filter_map(number).filter(|no| *no <= low && !x.packs.iter().any(|p| p.0.no == *no)).collect();
            for a in &moved { if let Some(no) = number(a) { waiting.remove(&no); } }
            for (a, f) in &x.files { if let Some(no) = number(a) {
                let known = matches!(a, At::Ready(_)) || matches!(a, At::Old(..)) && is.get(&f.c) != Some(&Is::Owed) && x.db.iter().all(|d| d.had(&path(0), &hash(f.c)));
                if !known || f.bad || !f.firm || x.safe.get(a) != Some(f) { waiting.remove(&no); }
            } }
            waiting.pop_last();
            let drop_ = |a: &At| number(a).is_some_and(|no| waiting.contains(&no));
            x.files.retain(|a, _| !drop_(a)); x.safe.retain(|a, _| !drop_(a));
            let files = &x.files;
            x.todo.retain(|a| files.contains_key(a));
            if let Some(e) = &mut self.engine[l] { e.forget_taken(|a| files.contains_key(a)) }
        }
        // A batch that is recorded, whatever comes back: what it was built on and brought along is never looked at again.
        for x in &mut self.l { for (p, _) in &mut x.packs { if x.db.iter().all(|d| d.points().any(|i| i == p.id)) { p.after = None; p.memory = Memory { past: vec![], points: Points::From(None) } } } }
        // A batch that was given up: of what it brought, only the paths are looked at.
        for x in &mut self.l { let low = x.db.iter().map(|d| d.head.released).min().unwrap(); for (p, _) in &mut x.packs { if p.no <= low { for i in &mut p.items { (i.base, i.new) = (None, None) } } } }
        // What anything but the lists of old versions and checkpoints speaks of, in the order in which it is found.
        let mut sent: Vec<Vec<Id>> = vec![];
        let (mut versions, mut points): (HashMap<Hash, usize>, HashSet<Id>) = (HashMap::default(), HashSet::default());
        self.all_names(false, &mut |n| match n { Name::Points(all) => sent.push(all.clone()), Name::Version(h) => { let n = versions.len(); versions.entry(*h).or_insert(n); } Name::Point(i) => drop(points.insert(*i)), _ => {} });
        let mut lists: Vec<(Vec<Id>, Vec<Past>)> = self.l.iter().flat_map(|x| x.db.iter().map(|d| (d.points().collect(), d.past().cloned().collect()))).collect();
        // Told in a checkpoint that nobody knows any more is the same as not told.
        for (own, past) in &mut lists { for p in past { p.told = p.told.filter(|t| own.contains(t) || points.contains(t) || sent.iter().any(|l| l.contains(t))) } }
        // A checkpoint in all lists never leaves one of them alone (`commit` watches the first), so told in one of these is
        // told for good, in whichever.
        let mut busy = HashSet::default();
        let packs: Vec<Vec<(Pack<Blob>, bool)>> = self.l.iter_mut().map(|x| std::mem::take(&mut x.packs)).collect();
        for (p, _) in packs.iter().flatten() { busy.extend(p.after) }
        let heads: Vec<Option<Id>> = self.l.iter_mut().flat_map(|x| &mut x.db).map(|d| d.head.point.take()).collect();
        self.all_names(false, &mut |n| if let Name::Point(i) = n { busy.insert(*i); });
        for (d, p) in self.l.iter_mut().flat_map(|x| &mut x.db).zip(heads) { d.head.point = p }
        for (x, p) in self.l.iter_mut().zip(packs) { x.packs = p }
        let common: Vec<Id> = lists[0].0.iter().filter(|i| lists.iter().all(|l| l.0.contains(i)) && sent.iter().all(|l| l.contains(i))).copied().collect();
        if let Some(first) = common.first() {
            let settled = |i: &Id| common.contains(i) && !busy.contains(i);
            for (p, _) in self.l.iter_mut().flat_map(|x| &mut x.packs) { if settled(&p.id) { p.id = *first } }
            // Both stand at the same one: then it does for all of them.
            let heads: HashSet<Option<Id>> = self.l.iter().flat_map(|x| x.db.iter().map(|d| d.head.point)).collect();
            if let (1, Some(Some(p))) = (heads.len(), heads.iter().next()) { if settled(p) { for d in self.l.iter_mut().flat_map(|x| &mut x.db) { d.head.point = Some(*first) } } }
            points.clear();
            self.all_names(false, &mut |n| if let Name::Point(i) = n { points.insert(*i); });
            for (own, past) in &mut lists {
                for p in past { if p.told.is_some_and(|t| settled(&t)) { p.told = Some(*first) } }
                own.retain(|i| i == first || !common.contains(i) || points.contains(i))
            }
            points.insert(*first);
            for l in &mut sent { l.retain(|i| i == first || !common.contains(i) || points.contains(i)) }
        }
        // Checkpoints next to each other that are in the same lists, and that nothing but `told` speaks of: told in one of them
        // is as good as told in the other. Without this an old disk makes the lists longer with every synchronization.
        {
            let mut same: HashMap<Id, Id> = HashMap::default();
            { let all: Vec<&Vec<Id>> = lists.iter().map(|l| &l.0).chain(&sent).collect();
            for own in &all { for w in own.windows(2) {
                if !points.contains(&w[0]) && !points.contains(&w[1]) && all.iter().all(|l| l.contains(&w[0]) == l.contains(&w[1]) && (!l.contains(&w[0]) || l.windows(2).any(|x| x == w))) { let one = same.get(&w[0]).copied().unwrap_or(w[0]); same.entry(w[1]).or_insert(one); }
            } } }
            for (own, past) in &mut lists { own.retain(|i| !same.contains_key(i)); for p in past { if let Some(t) = &mut p.told { if let Some(one) = same.get(t) { *t = *one } } } }
            for l in &mut sent { l.retain(|i| !same.contains_key(i)) }
        }
        points.extend(lists.iter().flat_map(|l| l.1.iter().filter_map(|p| p.told)));
        // An old version that is in no file and in no message is `DEAD`, whichever it was: only its path still counts.
        // Whether it was the one that is asked for is open each time (`had`), and both answers are tried.
        let real = self.contents();
        let place = |own: &[Id], t: Option<Id>| t.map(|t| own.iter().position(|x| *x == t));
        let dead = |h: &mut Hash| if !real.contains(&text(Some(*h))) { *h = hash(DEAD) };
        let order = |h: &Hash| versions.get(h).copied().unwrap_or(usize::MAX);
        for (own, past) in &mut lists { for p in past.iter_mut() { dead(&mut p.hash) } past.sort_by_key(|p| (order(&p.hash), place(own, p.told))); past.dedup() }
        self.all_names(false, &mut |n| if let Name::Past(all) = n { for p in all.iter_mut() { dead(&mut p.1) } all.sort_by_key(|p| order(&p.1)); all.dedup() });
        // Of checkpoints that nothing speaks of, next to each other in every list that has them, one is enough.
        let mut gone = HashSet::default();
        let all: Vec<&Vec<Id>> = lists.iter().map(|l| &l.0).chain(&sent).collect();
        for own in &all { for w in own.windows(2) {
            if !points.contains(&w[0]) && !points.contains(&w[1]) && all.iter().all(|l| l.contains(&w[0]) == l.contains(&w[1]) && (!l.contains(&w[0]) || l.windows(2).any(|x| x == w))) { gone.insert(w[1]); }
        } }
        for l in &mut sent { l.retain(|i| !gone.contains(i)) }
        let mut sent = sent.into_iter();
        self.all_names(false, &mut |n| if let Name::Points(l) = n { *l = sent.next().unwrap() });
        let new: Vec<Vec<Id>> = lists.iter().map(|l| l.0.iter().filter(|i| !gone.contains(i)).copied().collect()).collect();
        for (db, (own, past)) in self.l.iter_mut().flat_map(|x| &mut x.db).zip(new.into_iter().zip(lists.into_iter().map(|l| l.1))) { db.set_log(own, past) }

        let (mut versions, mut points, mut files): (HashMap<Hash, u8>, HashMap<Id, u128>, HashMap<i64, i64>) = (HashMap::default(), HashMap::default(), HashMap::default());
        // The core only asks which batch number is higher, and those of one laptop mean nothing to the other.
        for l in 0..self.l.len() { let there = self.there(l); self.batches(l, &mut |no| *no = there.partition_point(|n| n <= no) as u64) }
        let is = std::mem::take(&mut self.is);
        // The lists come last, so that their order does not depend on names that are given on the way.
        let mut look = self.clone();
        look.all_names(false, &mut |n| match n { Name::Version(h) if named(h) => { let n = versions.len() as u8 + 2; versions.entry(*h).or_insert(n); } Name::Point(i) => { let n = points.len() as u128 + 1; points.entry(*i).or_insert(n); } _ => {} });
        self.all_names(true, &mut |n| match n {
            Name::Version(h) => { if named(h) { let n = versions.len() as u8 + 2; *h = hash(*versions.entry(*h).or_insert(n)) } }
            Name::Point(i) => { let n = points.len() as u128 + 1; i.0 = *points.entry(*i).or_insert(n) }
            Name::File(s) => { let n = files.len() as i64 + 1; *s = sig(*files.entry(s.modified).or_insert(n)) }
            Name::Batch(_) | Name::Odd(_) | Name::Last(_) => {}
            Name::Points(l) => for i in l { let n = points.len() as u128 + 1; i.0 = *points.entry(*i).or_insert(n) },
            Name::Past(all) => for (_, h) in all { if *h != hash(DEAD) { *h = hash(versions[h]) } },
        });
        let made = std::mem::take(&mut self.made);
        let real = self.contents();
        let named = |c: u8| if c == 0 { Some(0) } else { versions.get(&hash(c)).copied().filter(|c| real.contains(c)) };
        self.made = made.into_iter().filter_map(|(a, b)| Some((named(a)?, named(b)?))).collect();
        self.is = is.into_iter().filter_map(|(c, i)| Some((*versions.get(&hash(c))?, i))).collect();
        self
    }
    /// The numbers of the batches that are still there.
    fn there(&self, l: usize) -> Vec<u64> {
        let x = &self.l[l];
        let names = x.files.keys().chain(x.safe.keys()).chain(&x.todo).chain(x.log.iter().flat_map(|(op, _)| match op { Op::Put(a, _) | Op::Remove(a) => [Some(a), None], Op::Move(a, b) => [Some(a), Some(b)] }).flatten());
        let mut all: Vec<u64> = names.filter_map(|a| if let At::New(no, _) | At::Old(no, _) | At::Ready(no) = a { Some(*no) } else { None }).chain(x.packs.iter().map(|p| p.0.no)).collect();
        all.sort(); all.dedup(); all
    }
    /// The batch numbers on this laptop.
    fn batches(&mut self, l: usize, f: &mut dyn FnMut(&mut u64)) {
        let f: Each = &mut |n| if let Name::Batch(no) = n { f(no) };
        let x = &mut self.l[l];
        for files in [&mut x.files, &mut x.safe] { let old = std::mem::take(files); *files = old.into_iter().map(|(mut a, y)| { a.names(f); (a, y) }).collect() }
        for (op, _) in &mut x.log { match op { Op::Put(a, _) | Op::Remove(a) => a.names(f), Op::Move(a, b) => { a.names(f); b.names(f) } } }
        x.todo = std::mem::take(&mut x.todo).into_iter().map(|mut a| { a.names(f); a }).collect();
        for p in &mut x.packs { p.0.names(f) }
        for db in &mut x.db { db.names(f) }
        if let Some((a, _)) = &mut x.held { a.names(f) }
        if let Some(Some(e)) = self.engine.get_mut(l) { e.names(f) }
    }
    fn free<T: Ord>(used: &BTreeSet<T>, all: impl Iterator<Item = T>) -> T { all.into_iter().find(|x| !used.contains(x)).unwrap() }
    fn new_version(&mut self) -> u8 {
        let mut used = BTreeSet::new(); self.all_names(true, &mut |n| if let Name::Version(h) = n { used.insert(text(Some(*h))); } else if let Name::Past(all) = n { used.extend(all.iter().map(|p| text(Some(p.1)))) }); used.extend(self.is.keys()); Self::free(&used, self.from.0..=LAST)
    }
    fn new_write(&mut self) -> i64 { let mut used = BTreeSet::new(); self.all_names(false, &mut |n| if let Name::File(s) = n { used.insert(s.modified); }); Self::free(&used, self.from.1..) }
    fn new_id(&mut self) -> Id { let mut used = BTreeSet::new(); self.all_names(true, &mut |n| match n { Name::Point(i) => drop(used.insert(i.0)), Name::Points(l) => used.extend(l.iter().map(|i| i.0)), _ => {} }); Id(Self::free(&used, self.from.2..)) }

    fn log(&mut self, l: usize, op: Op) { let x = &mut self.l[l]; play(&mut x.files, &op); match (&op, &mut x.held) { (Op::Move(a, b), Some(h)) if h.0 == *a => h.0 = b.clone(), (Op::Remove(a), Some(h)) if h.0 == *a => x.held = None, _ => {} } let (Op::Put(a, _) | Op::Remove(a) | Op::Move(a, _)) = &op; x.event |= *a == live(); if let Op::Move(_, b) = &op { x.event |= *b == live() } x.log.push((op, false)) }
    /// A person saves something new, what the other laptop has, or deletes the file.
    fn act(&mut self, l: usize, what: Act) -> bool {
        // Syncia moves the file aside for a moment while it lands another one: who saves then replaces that file.
        let was = match self.live(l) { 0 => self.l[l].files.iter().find(|(a, f)| matches!(a, At::Old(..)) && !f.bad).filter(|_| self.engine[l].is_none()).map_or(0, |x| x.1.c), c => c };
        let c = match what { Act::New => self.new_version(), Act::Same => self.live(1 - l), Act::Delete => 0 };
        if self.left == 0 || c == self.live(l) || what == Act::Same && c == 0 { return false }
        self.used();
        // The same text, written on both, and not known to be the same yet: whether it stays depends on who is asked first.
        // After a power cut this one may know it only from before the other one deleted it and wrote it again.
        let twice = was != 0 && self.live(1 - l) == was && (0..2).all(|x| self.row(x).agreed != Some(Some(hash(was))) || x == l && self.shaken);
        if let Some(i) = self.is.get_mut(&was) { *i = if c == 0 && !twice { Is::Leaving(l) } else { Is::Over } }
        {
            self.made.retain(|(new, old)| *new != c && *old != c); // a text that is saved again is new
            // Only what both had: who edits a version that the other laptop wrote by itself has not seen the other one.
            let both = Some(was).filter(|w| *w != 0 && self.row(l).agreed == Some(Some(hash(*w))));
            let from: Vec<u8> = self.made.iter().filter(|m| was != 0 && m.0 == was).map(|m| m.1).chain(both).filter(|x| *x != c).collect();
            if !self.shaken && !self.may.others && (self.may.open == [false; 2] || (0..2).all(|x| self.row(x).card.is_none())) { for x in from { self.made.insert((c, x)); } }
            // Put back here while its deletion or another edit is still on the way to the other laptop: the copy there says nothing.
            if c != 0 && (self.is.get(&c) != Some(&Is::Owed) || self.row(l).agreed == Some(Some(hash(c)))) { self.is.insert(c, Is::Fresh(l, what == Act::Same)); }
        }
        if c == 0 { self.log(l, Op::Remove(live())) } else { let n = self.new_write(); self.log(l, Op::Put(live(), File { c, n, firm: false, bad: false })) }
        true
    }
    /// The system has written everything to the disk by itself.
    fn rest(&mut self, l: usize) { let x = &mut self.l[l]; x.db.drain(..x.db.len() - 1); x.flushed = 0; for p in &mut x.packs { p.1 = true } for f in x.files.values_mut() { f.firm = true } x.safe = x.files.clone(); x.log.clear(); self.durable() }
    /// What is on a disk now is owed from now on. A new version that only waits there to be put in place is not: that
    /// laptop may have a newer one and send it back.
    fn durable(&mut self) {
        let here = |l: usize, c: u8, again: bool| { let x = &self.l[l]; x.safe.iter().any(|(a, f)| !matches!(a, At::New(..)) && f.c == c && f.firm && !f.bad) || !again && x.files.get(&live()).is_some_and(|f| f.c == c) && x.packs.iter().any(|p| p.1 && p.0.items.iter().any(|i| text(i.version()) == c)) };
        let on: Vec<u8> = self.is.iter().filter(|(c, i)| matches!(i, Is::Fresh(l, again) if here(*l, **c, *again) || !again && here(1 - l, **c, false))).map(|x| *x.0).collect();
        for i in self.is.values_mut() { if let Is::Leaving(l) = *i { let x = &self.l[l]; if x.log.is_empty() || !x.log.iter().any(|(op, _)| matches!(op, Op::Remove(a) if *a == live())) { *i = Is::Dead } } }
        for c in on { self.is.insert(c, Is::Owed); }
    }
    fn somewhere(&self, c: u8) -> bool {
        self.l[..2].iter().any(|x| x.files.values().chain(x.safe.values()).any(|f| f.c == c && !f.bad) || x.packs.iter().any(|p| p.0.items.iter().any(|i| text(i.version()) == c)))
    }
    /// The versions that are in a file or in a batch.
    fn contents(&self) -> HashSet<u8> {
        let files = self.l.iter().flat_map(|x| x.files.values().chain(x.safe.values()).map(|f| f.c).chain(x.log.iter().filter_map(|o| if let Op::Put(_, f) = &o.0 { Some(f.c) } else { None })));
        let packs = self.l.iter().flat_map(|x| x.packs.iter().flat_map(|p| p.0.items.iter().map(|i| text(i.version()))));
        let sent = self.wire.iter().flatten().filter_map(|m| if let Msg::Offer(b) = m { Some(b) } else { None }).flat_map(|b| b.items.iter().map(|i| i.new.as_ref().map_or(0, |b| b.0)));
        files.chain(packs).chain(sent).collect()
    }
    /// What a program does that keeps the file open: opens it, saves into it, closes it.
    fn hand(&mut self, l: usize, what: u32) {
        match (what, self.l[l].held.clone()) {
            (1 | 2, None) if self.hands > 0 && self.live(l) != 0 => { self.hands -= 1; self.l[l].held = Some((live(), (what == 2) as u8)) }
            (1, Some(_)) => self.l[l].held = None,
            (2, Some((at, _))) if self.hands > 0 => {
                if at == live() { if self.act(l, Act::New) { self.hands -= 1 } return }
                // Each of these saves is named in a question until somebody answers it. One more only after that, or this never ends.
                if (0..2).any(|x| !self.row(x).lost.is_empty()) { return }
                self.hands -= 1; let was = self.l[l].files[&at].c; if let Some(i) = self.is.get_mut(&was) { *i = Is::Over }
                let (c, n) = (self.new_version(), self.new_write()); self.is.insert(c, Is::Fresh(l, false)); self.log(l, Op::Put(at, File { c, n, firm: false, bad: false }))
            }
            _ => {}
        }
    }
    /// The disk goes back to an old state. What only the newer one had is gone, and that is the person's own doing.
    fn put_back(&mut self, l: usize) {
        self.fault(); self.hang_up(); self.engine[l] = None; let x = self.l.pop().unwrap(); self.l[l] = Laptop { all: true, held: None, todo: BTreeSet::new(), ..x }; self.went_back(l)
    }
    fn lose_records(&mut self, l: usize) { self.fault(); self.hang_up(); self.engine[l] = None; let x = &mut self.l[l]; x.db = vec![MemDb::default()]; x.packs.clear(); x.flushed = 0; x.all = true; x.todo.clear(); self.went_back(l) }
    fn went_back(&mut self, l: usize) {
        self.made.clear(); self.shaken = true;
        // What was edited or deleted here in that old state, and not synchronized: that edit is made again.
        if self.row(l).agreed != Some(Some(hash(self.live(l)))) { let c = self.live(l); self.is.remove(&c); if let Some(Some(h)) = self.row(l).agreed { self.is.remove(&text(Some(h))); } }
        for (c, i) in std::mem::take(&mut self.is) {
            // A deletion holds if the other laptop still knows of it.
            let i = match i {
                Is::Leaving(_) | Is::Dead => if self.live(1 - l) != c && self.l[1 - l].db.last().unwrap().had(&path(0), &hash(c)) { Is::Dead } else { Is::Over },
                Is::Fresh(x, true) if x == l => Is::Over,
                // What is only in the history of the other laptop was replaced or deleted there.
                i => if (0..2).any(|x| self.live(x) == c || self.row(x).lost.contains(&hash(c))) { i } else { Is::Over },
            };
            self.is.insert(c, i);
        }
    }
    fn used(&mut self) { if self.may.each < 9 { self.left -= 1 } }
    /// With `gap`, faults are counted apart from what a person does.
    fn fault(&mut self) { if self.may.gap > 0 { self.tired = 1 + self.may.gap } else { self.used() } }
    fn fails(&self) -> bool { if self.may.gap > 0 { self.tired == 0 } else { self.left > 0 } }
    fn quiet(&self) -> bool { self.wire.iter().all(|w| w.is_empty()) }
    /// The round has ended on both, or one of them is off.
    fn over(&self) -> bool { self.engine.iter().any(|e| e.is_none()) || self.engine.iter().flatten().all(|e| e.idle()) }
    fn hang_up(&mut self) { for w in &mut self.wire { w.clear() } for e in self.engine.iter_mut().flatten() { e.hang_up() } }
    fn lost(&self) -> Option<String> { if self.l.iter().any(|x| x.odd) { return Some("a common checkpoint left one list alone".into()) } self.is.iter().find(|(c, i)| matches!(i, Is::Owed | Is::Fresh(..)) && !self.somewhere(**c)).map(|(c, _)| format!("version {c} is gone")) }

    /// The program ends.
    fn stop(mut self, l: usize) -> World { self.from = (2, 1, 1); self.fault(); self.engine[l] = None; self.hang_up(); self.l[l].todo.clear(); self.l[l].all = true; if let Some(b) = &mut self.before { for s in &mut b.sent { s.late |= s.by == l } } self }
    /// Everything that a power cut can leave.
    fn cut(self, l: usize, damage: bool, out: &mut Vec<World>) {
        let base = self.stop(l);
        for k in 0..=base.l[l].log.len() {
            let mut files = base.l[l].safe.clone();
            for (op, _) in &base.l[l].log[..k] { play(&mut files, op) }
            // These were on the disk before the power went, so nothing excuses their loss.
            let there: HashSet<u8> = base.l[l].safe.values().map(|f| f.c).chain(base.l[l].log[..k].iter().filter_map(|(op, _)| if let Op::Put(_, f) = op { Some(f.c) } else { None })).collect();
            let now = base.l[l].files.clone(); // whether the content is there does not depend on the name
            for f in files.values_mut() { f.firm |= now.values().any(|x| x.n == f.n && x.firm) }
            let soft: Vec<At> = files.iter().filter(|x| !x.1.firm).map(|x| x.0.clone()).collect();
            for bad in 0..if damage { 1u32 << soft.len() } else { 1 } {
                let mut w = base.clone();
                let mut files = files.clone();
                for (i, a) in soft.iter().enumerate() { if bad >> i & 1 == 1 { files.get_mut(a).unwrap().bad = true } }
                for f in files.values_mut() { f.firm = true }
                for (c, i) in &mut w.is { if *i == Is::Leaving(l) && (files.get(&live()).is_some_and(|f| f.c == *c) || base.l[l].log[k..].iter().any(|(op, _)| matches!(op, Op::Remove(a) if *a == live()))) { *i = Is::Over } }
                let damaged: Vec<u8> = files.values().filter(|f| f.bad).map(|f| f.c).collect();
                { let x = &mut w.l[l]; x.safe = files.clone(); x.files = files; x.log.clear(); x.crashed = true; x.held = None; }
                // Something was damaged, and the other laptop still has the deleted file: it may come back, that is better than nothing.
                let other = w.live(1 - l);
                if bad != 0 && w.is.contains_key(&other) { for i in w.is.values_mut() { if matches!(i, Is::Dead | Is::Leaving(_)) { *i = Is::Over } } }
                // What is damaged has a content of its own.
                for a in soft.iter().filter(|a| w.l[l].files[a].bad).cloned().collect::<Vec<_>>() { let c = w.new_version(); w.is.insert(c, Is::Junk(l)); let x = &mut w.l[l]; x.files.get_mut(&a).unwrap().c = c; x.safe.get_mut(&a).unwrap().c = c }
                for d in 0..base.l[l].db.len() { for lost in [false, true] {
                    if lost && base.l[l].packs.iter().all(|p| p.1) { continue }
                    let mut w = w.clone(); let x = &mut w.l[l]; x.db = vec![x.db[d].clone()]; x.flushed = 0; x.packs.retain(|p| p.1 || !lost); for p in &mut x.packs { p.1 = true }
                    // What only this laptop had, and not on its disk yet, may go.
                    // A copy that only waits on the other laptop to be put in place may go too: that one may have something else there.
                    let filed = |x: usize, c: u8| w.l[x].files.values().chain(w.l[x].safe.values()).any(|f| f.c == c && !f.bad);
                    let gone: Vec<u8> = w.is.iter().filter(|(c, i)| match i { Is::Fresh(x, true) if *x == l => !filed(l, **c), Is::Fresh(..) => !(0..2).any(|x| filed(x, **c)) && (!there.contains(c) || damaged.contains(c)), _ => false }).map(|x| *x.0).collect(); for c in gone { w.is.insert(c, Is::Over); }
                    // What the records do not know of may be the power cut's doing: Syncia asks. That is no needless question.
                    w.made.clear(); w.shaken = true;
                    let (row, c) = (w.row(l), w.live(l));
                    if c == 0 && row.here().is_some() { for i in w.is.values_mut() { if matches!(i, Is::Dead | Is::Leaving(_)) { *i = Is::Over } } }
                    // Records that were flushed once and are lost all the same: rare enough for a question too many, but not for a loss.
                    if d < base.l[l].flushed { for i in w.is.values_mut() { if matches!(i, Is::Dead | Is::Leaving(_)) { *i = Is::Over } } }
                    w.durable(); out.push(w)
                } }
            }
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Act { New, Same, Delete }

/// One operation of the core, with a script of what happens before its calls. 0 is always "nothing".
struct Run { script: Vec<u32>, at: Cell<usize>, sizes: RefCell<Vec<u32>>, may: May, /** What is said of other files in this step. */ others: Cell<u8>, exits: Vec<World>, dirty: bool, calls: u32 }
struct Lap<'a> { w: &'a mut World, l: usize, r: &'a mut Run, /** 0, or 1 right after a start, or 2 after a power cut. */ boot: u8 }
impl Run {
    fn choose(&self, n: u32) -> u32 { let x = self.script.get(self.at.get()).copied().unwrap_or(0); self.at.set(self.at.get() + 1); self.sizes.borrow_mut().push(n); x }
}
impl Run {
    /// Nothing; one of them is new, before or after this file; there is a question about one; or an old version is news.
    fn others(&self) -> u32 { if !self.may.others { return 0 } if self.others.get() == 0 { self.others.set(1 + self.choose(5) as u8) } self.others.get() as u32 - 1 }
}
impl Lap<'_> {
    /// Another file than the one that all this is about: which of the others it is makes no difference.
    fn other(&self, at: &At) -> bool {
        if !self.w.may.others { return false }
        let (At::New(no, i) | At::Old(no, i)) = at else { return matches!(at, At::Live(p) if *p != path(0)) };
        let list = self.list(*no); let i = *i as usize; list.get(if i < list.len() { i } else { i - list.len() }).is_some_and(|p| *p != path(0))
    }
    /// The paths of a batch.
    fn list(&self, no: u64) -> Vec<Path> { let x = &self.w.l[self.l]; if let Some(p) = x.packs.iter().find(|p| p.0.no == no) { return p.0.items.iter().map(|i| i.path.clone()).collect() } self.lists(no) }
    fn lists(&self, no: u64) -> Vec<Path> {
        let [a, _] = others(); let c = self.w.l[self.l].files.get(&At::Ready(no)).filter(|f| !f.bad).map_or(0, |f| f.c);
        match LISTS.iter().position(|l| *l == c) { Some(0) => vec![path(0)], Some(1) => vec![a, path(0)], Some(2) => vec![a], Some(3) => vec![path(0), a], _ => vec![] }
    }
    fn other_row(&self) -> Row { let seen = Some(Seen { sig: Some(sig(0)), hash: hash(OTHER) }); match self.r.others() { 1 | 2 => Row { seen, ..Row::default() }, 3 => Row { seen, card: Some(None), ..Row::default() }, _ => Row::default() } }
    fn other_rows(&self, mut rows: Vec<(Path, Row)>) -> Vec<(Path, Row)> { match self.r.others() { 1 | 3 => rows.insert(0, (others()[0].clone(), self.other_row())), 2 => rows.push((others()[1].clone(), self.other_row())), _ => {} } rows }
    fn turn(&mut self, at: Option<&At>) -> Res<()> {
        self.r.calls += 1; assert!(self.r.calls < 10_000, "the core does not come to an end");
        let l = self.l;
        // A person can change the file at any time, but only this shows it.
        if self.r.may.during && self.w.left > 0 && self.r.may.save[l] && (at.is_none() || at == Some(&live())) {
            match self.r.choose(4) { 0 => {} x => { self.w.act(l, [Act::New, Act::Same, Act::Delete][x as usize - 1]); self.r.dirty = true } }
        }
        if self.r.may.open[l] && (at.is_none() || at == Some(&live()) || self.w.l[l].held.as_ref().is_some_and(|h| at == Some(&h.0))) { let x = self.r.choose(3); if x > 0 { self.w.hand(l, x); self.r.dirty = true } }
        // The program ends here, or the power goes. What the script does before is another run.
        if self.w.fails() && self.r.dirty && self.r.at.get() >= self.r.script.len() { self.r.dirty = false; if self.r.may.stop[l] { self.r.exits.push(self.w.clone().stop(l)) } if self.r.may.cut[l] { self.w.clone().cut(l, self.r.may.damage, &mut self.r.exits) } }
        Ok(())
    }
    fn x(&mut self) -> &mut Laptop { self.r.dirty = true; &mut self.w.l[self.l] }
    fn do_(&mut self, op: Op) { self.r.dirty = true; let l = self.l; self.w.log(l, op) }
}
impl Lap<'_> {
    fn stuck(&self, at: &At) -> bool { self.w.l[self.l].held.as_ref().is_some_and(|h| h.0 == *at && h.1 == 1) }
    /// A commit, as one of the steps in `proof/rules.py`.
    fn follow(&mut self, old: &MemDb, c: &Change) {
        let (l, new) = (self.l, self.w.l[self.l].db.last().unwrap()); let (a, b) = (follow::state(old, 0), follow::state(new, 0));
        let mut boot = self.boot; let (mut said, mut other, mut early) = ("-".to_string(), None, None);
        let g = self.w.before.as_mut().unwrap(); g.recent[l].retain(|s| *s != a); g.recent[l].push(a.clone());
        let kind = if let Some(n) = c.log.iter().find_map(|o| if let LogOp::Pass(i) = o { Some(*i) } else { None }) {
            let s = g.sent.iter_mut().find(|s| s.id == n).expect("nobody offered this"); said = s.said.clone();
            if s.by != l { other = Some(s.before.clone()); early = g.status[l].take(); s.done = Some(b.clone()); g.status[l] = Some(b.clone()); "receive" }
            else { other = Some(s.done.clone().expect("an answer without a landing")); if s.late { boot = 1 } "answer" }
        } else if let (Some(o), true) = (&new.head.offer, new.head.offer != old.head.offer) {
            said = follow::words(o, 0); let put = o.puts.iter().find(|x| x.path == path(0)).map(|x| text(x.new) as i64);
            let before = g.recent[l].iter().rev().chain([&b]).find(|s| put == Some(s.file) && s.agreed == a.agreed).map_or(a.clone(), |s| State { offer: a.offer, offered: a.offered, ..s.clone() });
            g.sent.push(Sent { id: o.id, by: l, before, said: said.clone(), done: None, late: false }); "offer"
        } else if let (None, Some(o)) = (&new.head.offer, &old.head.offer) { if g.sent.iter().any(|s| s.id == o.id && s.done.is_some()) { "withdraw-landed" } else { "withdraw" } }
        else if c.log.iter().any(|o| matches!(o, LogOp::Forget)) { "forget" } else { "local" };
        if matches!(kind, "receive" | "answer") { g.recent[l].clear() }
        follow::write(kind, l, boot, &said, [Some(&a), Some(&b), other.as_ref(), early.as_ref()], &String::new)
    }
}
impl syncia_core::Disk for Lap<'_> {
    type Body = Blob;
    fn changes(&mut self) -> Res<Changes> { self.turn(None)?; let x = &mut self.w.l[self.l]; let (all, some) = (std::mem::take(&mut x.all), std::mem::take(&mut x.event)); Ok(if all { Changes::All(x.files.contains_key(&live()).then(|| path(0)).into_iter().collect()) } else { Changes::Some(some.then(|| path(0)).into_iter().collect()) }) }
    fn stat(&mut self, at: &At) -> Res<Option<Sig>> { if self.other(at) { return Ok(matches!(at, At::New(..)).then(|| sig(0))) } self.turn(Some(at))?; Ok(self.w.l[self.l].files.get(at).map(|f| sig(f.n))) }
    fn look(&mut self, at: &At) -> Res<Option<Seen>> { if self.other(at) { return Ok(matches!(at, At::New(..)).then(|| Seen { sig: Some(sig(0)), hash: hash(OTHER) })) } self.turn(Some(at))?; Ok(self.w.l[self.l].files.get(at).map(|f| Seen { sig: Some(sig(f.n)), hash: hash(f.c) })) }
    fn read(&mut self, at: &At) -> Res<Option<Blob>> { if self.other(at) { let alone = self.w.l[self.l].db.last().unwrap().head.offer.as_ref().is_some_and(|o| !o.puts.iter().any(|x| x.path == path(0))); return Ok((!alone || self.r.choose(2) == 0).then_some(Blob(OTHER))) } self.turn(Some(at))?; Ok(self.w.l[self.l].files.get(at).map(|f| Blob(f.c))) }
    fn write(&mut self, at: &At, b: &Blob) -> Res<()> { if self.other(at) { return self.turn(Some(&At::Kept(0))) } self.turn(Some(at))?; let n = self.w.new_write(); self.do_(Op::Put(at.clone(), File { c: b.0, n, firm: false, bad: false })); self.x().todo.insert(at.clone()); Ok(()) }
    fn ready(&mut self, no: u64, paths: &[&Path]) -> Res<()> { let c = LISTS[match paths.iter().position(|p| **p == path(0)) { None => 2, Some(0) => if paths.len() > 1 { 3 } else { 0 }, Some(_) => 1 }]; let at = At::Ready(no); self.turn(Some(&at))?; let n = self.w.new_write(); self.do_(Op::Put(at.clone(), File { c, n, firm: false, bad: false })); self.x().todo.insert(at); Ok(()) }
    fn ready_paths(&mut self, no: u64) -> Res<Vec<Path>> { Ok(self.lists(no)) }
    fn rename(&mut self, from: &At, to: &At) -> Res<Moved> {
        if self.other(from) { self.turn(Some(&At::Kept(0)))?; return Ok(if matches!(from, At::New(..)) { [Moved::Done(Some(sig(0))), Moved::Busy, Moved::No][self.r.choose(3) as usize] } else { Moved::No }) }
        self.turn(if *from == live() || *to == live() { None } else { Some(from) })?; if self.stuck(from) { return Ok(Moved::Busy) } let x = &self.w.l[self.l]; let Some(f) = x.files.get(from).copied().filter(|_| !x.files.contains_key(to)) else { return Ok(Moved::No) };
        self.do_(Op::Move(from.clone(), to.clone())); let x = self.x(); x.todo.remove(from); x.todo.insert(to.clone()); Ok(Moved::Done(Some(sig(f.n))))
    }
    fn remove(&mut self, at: &At) -> Res<()> { self.turn(Some(at))?; if self.w.l[self.l].files.contains_key(at) { self.do_(Op::Remove(at.clone())); self.x().todo.remove(at); } Ok(()) }
    fn keep(&mut self, from: &At, _: Option<&Path>) -> Res<Option<At>> { let x = &self.w.l[self.l]; if !x.files.contains_key(from) || self.stuck(from) { return Ok(None) } let n = (0..).find(|n| { let a = At::Kept(*n); !x.files.contains_key(&a) && !x.safe.contains_key(&a) && !x.log.iter().any(|(op, _)| matches!(op, Op::Move(_, b) if *b == a)) }).unwrap(); let to = At::Kept(n); self.rename(from, &to)?; Ok(Some(to)) }
    fn in_use(&mut self, at: &At) -> Res<bool> { self.turn(Some(at))?; if !self.w.l[self.l].held.as_ref().is_some_and(|h| h.0 == *at) { return Ok(false) } if self.w.l[self.l].held.as_ref().unwrap().1 == 0 && self.r.choose(2) == 1 { self.x().held.as_mut().unwrap().1 = 2; return Ok(false) } Ok(true) }
    /// Damage that cannot be told from another file is the second answer.
    fn damaged(&mut self, at: &At, _: &Blob) -> Res<bool> { let bad = self.w.l[self.l].files.get(at).is_some_and(|f| f.bad); Ok(bad && self.r.choose(2) == 0) }
    fn leftovers(&mut self) -> Res<Vec<At>> { Ok(self.w.l[self.l].files.keys().filter(|a| !matches!(a, At::Live(_) | At::Kept(_))).cloned().collect()) }
    /// Proved for Linux in `verify/proof/files.rs`: the content of what this run wrote, moved or was told of. The names are in the file system's journal, in order.
    fn flush(&mut self) -> Res<()> { self.turn(Some(&At::Kept(0)))?; let x = self.x(); for a in std::mem::take(&mut x.todo) { if let Some(f) = x.files.get_mut(&a) { f.firm = true; let n = f.n; for f in x.safe.values_mut() { f.firm |= f.n == n } } } for o in &mut x.log { o.1 = true } Ok(()) }
    fn harden(&mut self) -> Res<()> { self.turn(Some(&At::Kept(0)))?; let x = self.x(); let k = x.log.iter().take_while(|o| o.1).count(); for (op, _) in x.log.drain(..k) { play(&mut x.safe, &op) } for f in x.safe.values_mut() { f.firm |= x.files.values().any(|y| y.n == f.n && y.firm) } x.db.drain(..x.flushed); x.flushed = 0; self.w.durable(); Ok(()) }
    fn packs(&mut self) -> Vec<u64> { self.w.l[self.l].packs.iter().map(|p| p.0.no).collect() }
    /// Also names the files that an earlier run may have put in place and not flushed: `local/src/place.rs`.
    fn pack(&mut self, no: u64) -> Option<Pack<Blob>> { let x = &mut self.w.l[self.l]; let p = x.packs.iter().find(|p| p.0.no == no).map(|p| p.0.clone())?; for i in 0..p.items.len() { if p.items[i].path == path(0) { x.todo.insert(live()); x.todo.insert(At::Old(no, i as u32)); } } Some(p) }
    fn room(&self, puts: &[Put]) -> usize { if puts.len() > 1 && self.r.choose(2) == 1 { 1 } else { puts.len() } }
    fn add_pack(&mut self, p: Pack<Blob>) -> Res<()> { self.turn(Some(&At::Kept(0)))?; self.x().packs.push((p, false)); Ok(()) }
    fn flush_packs(&mut self) -> Res<()> { self.turn(Some(&At::Kept(0)))?; for p in &mut self.x().packs { p.1 = true } self.w.durable(); Ok(()) }
    fn drop_packs(&mut self, no: u64) -> Res<()> { self.x().packs.retain(|p| p.0.no > no); Ok(()) }
}
impl Store for Lap<'_> {
    fn head(&self) -> Head { self.w.l[self.l].db.last().unwrap().head.clone() }
    fn row(&self, p: &Path) -> Row { if *p != path(0) { return Row::default() } self.w.l[self.l].db.last().unwrap().row(p) }
    fn rows(&self) -> Vec<(Path, Row)> { self.other_rows(self.w.l[self.l].db.last().unwrap().rows()) }
    fn open_rows(&self) -> Vec<(Path, Row)> { self.other_rows(self.w.l[self.l].db.last().unwrap().open_rows()) }
    fn had(&self, p: &Path, h: &Hash) -> bool { if *p != path(0) { return false } let db = self.w.l[self.l].db.last().unwrap(); if !db.had(p, h) && db.had(p, &hash(DEAD)) && !self.w.contents().contains(&text(Some(*h))) { return self.r.choose(2) == 1 } self.w.l[self.l].db.last().unwrap().had(p, h) }
    fn past(&self) -> Vec<Past> { self.w.l[self.l].db.last().unwrap().past().cloned().collect() }
    fn untold(&self, again: Option<Id>) -> Vec<Past> { let mut all = self.w.l[self.l].db.last().unwrap().untold(again); if self.r.others() == 4 { all.push(Past { path: others()[0].clone(), hash: hash(OTHER), told: None }) } all }
    fn points(&self) -> Vec<Id> { self.w.l[self.l].db.last().unwrap().points().collect() }
    fn commit(&mut self, mut c: Change) -> Res<()> { if self.w.may.others { c.rows.retain(|p, _| *p == path(0)); c.log.retain(|o| !matches!(o, LogOp::Had(p) if p.path != path(0))) } self.turn(Some(&At::Kept(0)))?; let all: Vec<Vec<Id>> = self.w.l.iter().flat_map(|x| x.db.iter().map(|d| d.points().collect())).collect(); let x = self.x(); let first = { let own: Vec<Id> = x.db.last().unwrap().points().collect(); own.into_iter().find(|i| all.iter().all(|l| l.contains(i))) };
        let old = x.db.last().unwrap().clone(); let mut d = old.clone(); d.apply(c.clone());
        if let Some(f) = first { if d.points().next().is_some() && !d.points().any(|i| i == f) { x.odd = true } } if x.db.last() != Some(&d) { x.db.push(d) } if self.w.before.is_some() { self.follow(&old, &c) } Ok(()) }
    fn flush_records(&mut self) -> Res<()> { self.turn(Some(&At::Kept(0)))?; let x = self.x(); x.flushed = x.db.len() - 1; Ok(()) }
}
impl Env for Lap<'_> {
    fn random(&mut self) -> Id { self.w.new_id() }
    fn crashed(&self) -> bool { self.w.l[self.l].crashed }
    /// Whether so many files are gone that Syncia asks.
    fn many(&self) -> usize { if self.w.may.others && self.r.choose(2) == 1 { 1 } else { usize::MAX } }
}

#[derive(Clone, Debug)]
enum Step { Start(usize), Begin(usize), Deliver(usize), Tidy(usize), Forget(usize), Answer(usize, Keep) }
impl World {
    fn step(&mut self, s: &Step, r: &mut Run) {
        let (Step::Start(l) | Step::Begin(l) | Step::Tidy(l) | Step::Forget(l) | Step::Deliver(l) | Step::Answer(l, _)) = *s;
        if let Step::Begin(0) = s { self.left = self.may.each; self.tired = self.tired.saturating_sub(1); if self.may.open != [false; 2] { self.hands = 2 } }
        let mut from = (2, 1, 1);
        self.all_names(true, &mut |n| match n { Name::Version(h) if named(h) => from.0 = from.0.max(text(Some(*h)) + 1), Name::File(s) => from.1 = from.1.max(s.modified + 1), Name::Point(i) => from.2 = from.2.max(i.0 + 1), Name::Points(l) => for i in l { from.2 = from.2.max(i.0 + 1) }, _ => {} });
        self.from = from;
        let msg = if let Step::Deliver(_) = s { self.wire[l].pop_front() } else { None };
        let mut e = match s { Step::Start(_) => { let boot = 1 + self.l[l].crashed as u8; let mut lap = Lap { w: self, l, r, boot }; let e = Engine::start(&mut lap, SIDES[l]).unwrap(); self.l[l].crashed = false; e } _ => self.engine[l].take().unwrap() };
        if let Step::Answer(_, _) = s {
            // Both versions of the question are decided about, and so are the lost ones that it names. That is all that the judge knows of it.
            let rows = [self.row(0), self.row(1)]; for v in rows.iter().flat_map(|r| [r.here(), r.card.flatten()].into_iter().chain(r.lost.iter().map(|h| Some(*h)))).chain([hash(self.live(l))].map(Some)) { if let Some(i) = self.is.get_mut(&text(v)) { *i = Is::Over } }
            self.used()
        }
        let mut lap = Lap { w: self, l, r, boot: 0 };
        let out = match s { Step::Start(_) => vec![], Step::Begin(_) => e.begin(&mut lap, 1).unwrap(), Step::Tidy(_) => { e.tidy(&mut lap).unwrap(); vec![] } Step::Forget(_) => { e.forget(&mut lap).unwrap(); vec![] } Step::Answer(_, keep) => { e.choose(&mut lap, &path(0), *keep).unwrap(); vec![] } Step::Deliver(_) => e.receive_msg(&mut lap, 1, msg.unwrap()).unwrap() };
        let _ = lap.turn(Some(&At::Kept(0))); // the moment before the answer leaves
        self.engine[l] = Some(e);
        if let (Some(b), true) = (&mut self.before, out.iter().any(|m| matches!(m, Msg::Status(_)))) { b.status[l] = Some(follow::state(self.l[l].db.last().unwrap(), 0)) }
        self.wire[1 - l].extend(out);
        self.from = (2, 1, 1);
    }
    fn round(&mut self) {
        let calm = || Run { script: vec![], at: Cell::new(0), sizes: RefCell::new(vec![]), may: May::default(), others: Cell::new(0), exits: vec![], dirty: false, calls: 0 };
        self.hang_up();
        for l in 0..2 { if self.engine[l].is_none() { self.step(&Step::Start(l), &mut calm()) } }
        for l in 0..2 { self.step(&Step::Begin(l), &mut calm()) }
        for _ in 0..100 { let Some(l) = (0..2).find(|l| !self.wire[*l].is_empty()) else { break }; self.step(&Step::Deliver(l), &mut calm()) }
        for l in 0..2 { self.step(&Step::Tidy(l), &mut calm()) }
    }
    /// A laptop on which nothing goes wrong tidies up as soon as all is quiet: when it does that makes no difference to what it sends.
    fn settle(&mut self) {
        for l in 0..2 { if !self.may.cut[l] { self.rest(l) } }
        if !self.quiet() { return }
        for l in 0..2 { if !self.may.stop[l] && self.engine[l].is_some() { for _ in 0..3 { let mut r = Run { script: vec![], at: Cell::new(0), sizes: RefCell::new(vec![]), may: May::default(), others: Cell::new(0), exits: vec![], dirty: false, calls: 0 }; self.step(&Step::Tidy(l), &mut r); self.rest(l); if !self.l[l].files.keys().any(|a| matches!(a, At::New(..) | At::Old(..) | At::Ready(_))) { break } } } }
    }
    /// If nothing more happens and all works: is something wrong then?
    fn judge(&self) -> Option<String> {
        let mut w = self.clone(); w.before = None; w.l.truncate(2); for x in &mut w.l { if x.held.take().is_some() { x.all = true } }
        for _ in 0..if self.may.others || self.may.cut != [false; 2] || self.may.open != [false; 2] || self.may.old.is_some() || self.may.lose.is_some() { 3 } else { 1 } { w.round(); if !w.quiet() || !w.over() { return Some("a round does not end".into()) } }
        let (now, rows) = ([w.live(0), w.live(1)], [w.row(0), w.row(1)]);
        let card = rows.iter().any(|r| r.card.is_some());
        if now[0] != now[1] && !card { return Some(format!("the files differ, and nobody says so: {now:?}")) }
        if now[0] == now[1] && w.is.get(&now[0]) == Some(&Is::Dead) { return Some(format!("version {} was deleted and is back", now[0])) }
        if let Some((c, _)) = w.is.iter().find(|(c, i)| matches!(i, Is::Junk(l) if now[1 - l] == **c)) { return Some(format!("damaged content, version {c}, went to the other laptop: {now:?}")) }
        if let Some(l) = (0..2).find(|l| rows[*l].card.is_some_and(|c| text(c) != now[1 - l])) { return Some(format!("the question on laptop {l} shows something else than what the other one has: {now:?}")) }
        // What counts as told is known to the other one: a gap shows only much later, as a deleted file that comes back.
        let db = [0, 1].map(|l| w.l[l].db.last().unwrap());
        if self.l.len() == 2 && !self.may.forget && self.may.old.is_none() && self.may.lose.is_none() && db[0].head.point == db[1].head.point {
            if let Some(l) = (0..2).find(|l| db[*l].past().any(|x| x.hash != hash(DEAD) && x.told.is_some() && !db[1 - l].had(&x.path, &x.hash) && !db[1 - l].had(&x.path, &hash(DEAD)) && { let r = w.row(1 - l); r.agreed != Some(Some(x.hash)) && !r.lost.contains(&x.hash) })) { return Some(format!("laptop {} does not know of an old version that counts as told", 1 - l)) }
        }
        // Many files gone at once are worth a question, and it stays open whatever comes after it.
        // So is a save that went into a file which Syncia had moved away.
        let named = rows.iter().any(|r| r.lost.iter().any(|h| w.is.get(&text(Some(*h))) == Some(&Is::Owed)));
        if card && !named && !self.may.others && (w.made.contains(&(now[0], now[1])) || w.made.contains(&(now[1], now[0]))) { return Some(format!("a needless question, one was made from the other: {now:?}")) }
        w.is.iter().find(|(c, i)| **i == Is::Owed && !now.contains(c) && !(card && rows.iter().any(|r| r.lost.contains(&hash(**c))))).map(|(c, _)| format!("version {c} is gone without a word: the files are {now:?}"))
    }
    /// All that can come next, each with what it was.
    fn next(&self, may: May, out: &mut Vec<(String, World)>) {
        for l in 0..2 {
            // Not needed: a power cut that keeps all of it leads to the same, and nothing else shows it.
            if std::env::var("REST").is_ok() && (!self.l[l].log.is_empty() || self.l[l].files.values().any(|f| !f.firm)) { let mut w = self.clone(); w.rest(l); out.push((format!("laptop {l}: all is on the disk"), w)) }
            if self.engine[l].is_none() { self.runs(Step::Start(l), may, out) } else if may.stop[l] && self.fails() { out.push((format!("laptop {l}: stop"), self.clone().stop(l))) }
            if may.cut[l] && self.fails() { let mut all = vec![]; self.clone().cut(l, may.damage, &mut all); out.extend(all.into_iter().map(|w| (format!("laptop {l}: power cut"), w))) }
            if self.quiet() && self.engine[l].is_some() && may.stop[l] { self.runs(Step::Tidy(l), may, out) }
            if self.quiet() && self.engine[l].is_some() && may.forget && self.l[l].db.last().unwrap().past().next().is_some() { self.runs(Step::Forget(l), may, out) }
            if self.quiet() && may.old == Some(l) {
                if self.l.len() == 2 { let mut w = self.clone(); w.rest(l); let x = Laptop { held: None, ..w.l[l].clone() }; w.l.push(x); out.push((format!("laptop {l}: a copy of the disk is made"), w)) }
                else if self.fails() { let mut w = self.clone(); w.put_back(l); out.push((format!("laptop {l}: the copy of the disk is put back"), w)) }
            }
            if self.quiet() && may.lose == Some(l) && self.fails() { let mut w = self.clone(); w.lose_records(l); out.push((format!("laptop {l}: the records are lost"), w)) }
            let row = self.row(l); if may.answer && self.left > 0 && self.quiet() && self.engine[l].is_some() && row.card.is_some() && row.choice.is_none() { for keep in [Keep::Mine, Keep::Theirs] { self.run(Step::Answer(l, keep), may, "", out) } }
        }
        if !self.quiet() { for l in 0..2 { if !self.wire[l].is_empty() { self.runs(Step::Deliver(l), may, out) } } if self.fails() { let mut w = self.clone(); w.fault(); w.hang_up(); out.push(("the connection breaks".into(), w)) } }
        else if self.engine.iter().all(|e| e.is_some()) {
            // Both begin at once: what the first one does does not touch the second.
            let mut firsts = vec![]; self.runs(Step::Begin(0), may, &mut firsts);
            for (s, w) in firsts { if w.quiet() { out.push((s, w)) } else { let mut o = vec![]; w.runs(Step::Begin(1), may, &mut o); out.extend(o.into_iter().map(|(t, w)| (format!("{s}, {t}"), w))) } }
        }
    }
    /// A step, with what a person does on that laptop since its last one. What is done at other times is the same.
    fn runs(&self, s: Step, may: May, out: &mut Vec<(String, World)>) {
        let (Step::Start(l) | Step::Begin(l) | Step::Deliver(l) | Step::Tidy(l) | Step::Forget(l) | Step::Answer(l, _)) = s;
        self.run(s.clone(), may, "", out);
        for (a, w) in self.acts(l) { w.run(s.clone(), may, &format!("laptop {l}: {a}, "), out) }
    }
    fn acts(&self, l: usize) -> Vec<(String, World)> {
        let mut all: Vec<(String, World)> = vec![];
        if !self.may.save[l] { return all }
        for a in [Act::New, Act::Same, Act::Delete] {
            let mut w = self.clone(); if !w.act(l, a) { continue }
            // A power cut may bring back the one before the last. More than one before that is no different.
            if self.may.cut[l] { for b in [Act::New, Act::Same, Act::Delete] { let mut v = w.clone(); if v.act(l, b) { all.push((format!("{a:?}, {b:?}"), v)) } } }
            all.push((format!("{a:?}"), w))
        }
        all
    }
    fn run(&self, s: Step, may: May, before: &str, out: &mut Vec<(String, World)>) {
        let mut script = vec![];
        loop {
            let mut r = Run { script: script.clone(), at: Cell::new(0), sizes: RefCell::new(vec![]), may, others: Cell::new(0), exits: vec![], dirty: true, calls: 0 };
            let mut w = self.clone(); w.step(&s, &mut r);
            out.extend(r.exits.into_iter().map(|w| (format!("{before}{s:?} {script:?}, and interrupted"), w)));
            out.push((format!("{before}{s:?} {script:?}"), w));
            // The next script: like counting.
            let sizes = r.sizes.into_inner(); script.resize(sizes.len(), 0);
            loop { match script.pop() { None => return, Some(x) if x + 1 < sizes[script.len()] => { script.push(x + 1); break } _ => {} } }
        }
    }
    /// In one line.
    fn line(&self) -> String {
        let v = |x: Version| -> String { match text(x) { 0 => "-".into(), DEAD => "old".into(), c => ((b'a' + c - 2) as char).to_string() } };
        let one = |l: usize| { let x = &self.l[l]; let r = self.row(l); let d = x.db.last().unwrap();
            format!("{:?} seen {} agreed {} card {} lost {:?}{}{} past {:?} points {:?} at {:?} offer {} db {} log {} packs {} todo {} {}", x.files.iter().map(|(a, f)| format!("{a:?}={}#{}{}{}", v(Some(hash(f.c))), f.n, if f.firm { "" } else { "~" }, if f.bad { "!" } else { "" })).collect::<Vec<_>>(),
                r.seen.map_or("-".into(), |s| format!("{}#{}", v(Some(s.hash)), s.sig.map_or(0, |s| s.modified))), r.agreed.map_or("?".into(), v), r.card.map_or("".into(), v), r.lost.iter().map(|h| v(Some(*h))).collect::<Vec<_>>(), if r.doubt { " doubt" } else { "" }, if r.loses { " loses" } else { "" },
                d.past().map(|p| format!("{}/{}", v(Some(p.hash)), p.told.map_or(0, |t| t.0))).collect::<Vec<_>>(), d.points().map(|i| i.0).collect::<Vec<_>>(), d.head.point.map(|p| p.0), d.head.offer.as_ref().map_or("".into(), |o| format!("{} {} {:?} {:?}", o.id.0, o.whole, o.notes, o.puts)), x.db.len(), x.log.len(), x.packs.len(), x.todo.len(), self.engine[l].as_ref().map_or("off".into(), |e| format!("{e:?}"))) };
        format!("0: {}\n   1: {}\n   wire {:?} {:?}", one(0), one(1), self.wire, self.is)
    }
    fn key(&self) -> u128 { let mut m = Mix::default(); self.hash(&mut m); (m.finish() as u128) << 64 | m.0 as u128 }
}
pub struct Found { pub why: String, pub steps: Vec<String> }
/// Versions and checkpoints as numbers.
impl Names for State {
    fn names(&mut self, f: Each) {
        for v in [&mut self.file, &mut self.agreed, &mut self.offered] { if *v > 0 { let mut h = hash(*v as u8); f(Name::Version(&mut h)); *v = text(Some(h)) as i64 } }
        for p in [&mut self.point, &mut self.offer] { if *p >= 0 { let mut i = Id(*p as u128); f(Name::Point(&mut i)); *p = i.0 as i64 } }
        let mut all: Vec<Id> = self.chain.iter().map(|i| Id(*i as u128)).collect(); f(Name::Points(&mut all)); self.chain = all.iter().map(|i| i.0 as i64).collect()
    }
}
struct Shared { todo: VecDeque<(World, u32)>, seen: HashSet<u128>, from: Vec<(u32, u32)>, busy: usize, found: Option<Found>, tried: u64, said: u64, lines: Vec<Vec<(String, String)>> }
/// `Ok`: nothing new comes any more. The number of states, and of steps tried.
pub fn close(bug: &'static str, may: May, most: usize, threads: usize) -> (Result<bool, Found>, usize, u64) {
    let (start, secs) = (std::time::Instant::now(), std::env::var("SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(u64::MAX));
    let first = World::new(may).plain();
    let shared = Arc::new((Mutex::new(Shared { seen: [first.key()].into_iter().collect(), todo: [(first, 0)].into(), from: vec![(0, 0)], busy: 0, found: None, tried: 0, said: 0, lines: vec![] }), Condvar::new()));
    std::thread::scope(|scope| for _ in 0..threads { let shared = shared.clone(); scope.spawn(move || {
        syncia_core::plant(bug);
        let (lock, more) = &*shared;
        loop {
            let mut s = lock.lock().unwrap();
            let (w, id) = loop {
                if s.found.is_some() || s.seen.len() > most || start.elapsed().as_secs() > secs { s.lines.push(follow::take().0); more.notify_all(); return }
                // The shortest way first, until there are too many of them for the memory.
                let next = if s.todo.len() < 20_000 { s.todo.pop_front() } else { s.todo.pop_back() };
                if let Some(x) = next { s.busy += 1; break x }
                if s.busy == 0 { s.lines.push(follow::take().0); more.notify_all(); return }
                s = more.wait(s).unwrap()
            };
            drop(s);
            let mut out = vec![]; let mut wrong = None;
            if w.quiet() && std::env::var("FAST").is_err() {
                let with = |v: &World, l| { let mut all = v.acts(l); all.push((String::new(), v.clone())); all };
                'all: for (a, v) in with(&w, 0) { for (b, v) in with(&v, 1) { if let Some(why) = v.judge() { wrong = Some((why, format!("laptop 0: {a}; laptop 1: {b}; and then all is quiet"))); break 'all } } }
            }
            w.next(may, &mut out);
            let tried = out.len() as u64; let mut here = HashSet::default(); let mut new = vec![];
            for (n, (name, mut w)) in out.into_iter().enumerate() { if name.contains("Deliver") && w.quiet() && !w.over() { wrong.get_or_insert(("both wait for each other".into(), name)); continue } w.settle(); if let Some(why) = w.lost() { wrong.get_or_insert((why, name)); continue } let w = w.plain(); let k = w.key(); if here.insert(k) { new.push((k, n as u32, w)) } }
            let mut s = lock.lock().unwrap();
            s.busy -= 1; s.tried += tried;
            if std::env::var("SHOW").is_err() && start.elapsed().as_secs() >= s.said + 30 { s.said = start.elapsed().as_secs(); eprintln!("  {} s: {} states, {} of them to do", s.said, s.seen.len(), s.todo.len()) }
            if let (Some((why, last)), None) = (wrong, &s.found) {
                let mut way = vec![]; let mut at = id; while at != 0 { let (up, n) = s.from[at as usize]; way.push(n); at = up }
                let mut w = World::new(may).plain(); let mut steps = vec![];
                for n in way.into_iter().rev() { let mut out = vec![]; w.next(may, &mut out); let (name, mut v) = out.swap_remove(n as usize); v.settle(); w = v.plain(); steps.push(format!("{name}\n   {}", w.line())) }
                steps.push(last);
                s.found = Some(Found { why, steps });
            }
            for (k, name, w) in new { if s.seen.insert(k) { let n = s.from.len() as u32; s.from.push((id, name)); s.todo.push_back((w, n)) } }
            more.notify_all()
        }
    }); });
    let mut s = shared.0.lock().unwrap();
    let lines: BTreeSet<String> = s.lines.drain(..).flatten().map(|l| l.0).collect(); for l in lines { println!("{l}") }
    if std::env::var("LEVELS").is_ok() { let mut d = vec![0u32; s.from.len()]; let mut n = vec![0; 200]; n[0] = 1; for i in 1..d.len() { d[i] = d[s.from[i].0 as usize] + 1; n[d[i] as usize] += 1 } println!("{:?}", n.iter().take_while(|x| **x > 0).collect::<Vec<_>>()) }
    if std::env::var("STAT").is_ok() {
        let all: Vec<World> = s.todo.iter().step_by(7).map(|x| x.0.clone()).collect();
        let count = |name: &str, f: &dyn Fn(&mut World)| { let n: HashSet<u128> = all.iter().map(|w| { let mut w = w.clone(); f(&mut w); w.plain().key() }).collect(); println!("without {name}: {} of {}", n.len(), all.len()) };
        let table = |name: &str, f: &dyn Fn(&World) -> String| { let mut n: BTreeMap<String, u32> = BTreeMap::new(); for w in &all { *n.entry(f(w)).or_default() += 1 } let mut n: Vec<_> = n.into_iter().collect(); n.sort_by_key(|x| std::cmp::Reverse(x.1)); println!("{name}: {:?}", &n[..n.len().min(14)]) };
        for l in 0..2 { table("db", &|w| w.l[l].db.len().to_string()); table("log", &|w| w.l[l].log.len().to_string()); table("packs", &|w| w.l[l].packs.len().to_string()); table("points", &|w| w.l[l].db.iter().map(|d| d.points().count()).max().unwrap().to_string()); table("past", &|w| w.l[l].db.iter().map(|d| d.past().count()).max().unwrap().to_string()); table("files", &|w| w.l[l].files.keys().map(|a| match a { At::Live(_) => "L", At::Kept(_) => "K", At::New(..) => "n", At::Old(..) => "o", _ => "r" }).collect::<String>()); table("crashed", &|w| format!("{} {} {}", w.l[l].crashed, w.engine[l].is_some(), w.l[l].all)); }
        table("lost", &|w| format!("{:?}", [0, 1].map(|l| w.l[l].db.iter().map(|d| d.row(&path(0)).lost.len()).max().unwrap()))); table("kept", &|w| format!("{:?}", [0, 1].map(|l| w.l[l].files.keys().filter(|a| matches!(a, At::Kept(_))).count()))); table("versions", &|w| { let mut v = BTreeSet::new(); w.clone().all_names(true, &mut |n| if let Name::Version(h) = n { v.insert(text(Some(*h))); }); v.len().to_string() });
        table("quiet", &|w| format!("{} {}", w.quiet(), w.shaken)); table("wire", &|w| format!("{:?}", [0, 1].map(|l| w.wire[l].iter().map(|m| match m { Msg::Hello(_) => 'h', Msg::Status(_) => 's', Msg::Offer(_) => 'o', Msg::Answer(_) => 'a', Msg::Turn => 't', Msg::Done => 'd' }).collect::<String>()))); table("is", &|w| w.is.len().to_string()); table("made", &|w| w.made.len().to_string());
        count("nothing", &|_| {});
        count("wire", &|w| w.hang_up());
        count("event", &|w| for x in &mut w.l { x.event = false });
        count("engine", &|w| for e in w.engine.iter_mut() { *e = None });
        count("log", &|w| for x in &mut w.l { for d in &mut x.db { d.set_log(vec![], vec![]) } });
        count("past", &|w| for x in &mut w.l { for d in &mut x.db { let p = d.points().collect(); d.set_log(p, vec![]) } });
        count("points", &|w| for x in &mut w.l { for d in &mut x.db { let p = d.past().cloned().collect(); d.set_log(vec![], p) } });
        count("head", &|w| for x in &mut w.l { for d in &mut x.db { d.head = Head::default() } });
        count("offer", &|w| for x in &mut w.l { for d in &mut x.db { d.head.offer = None } });
        count("packs", &|w| for x in &mut w.l { x.packs.clear() });
        count("files", &|w| for x in &mut w.l { x.files.clear(); x.safe.clear() });
        count("judge", &|w| w.is.clear());
        count("rows", &|w| for x in &mut w.l { for d in &mut x.db { d.apply(Change { rows: [(path(0), Row::default())].into(), head: d.head.clone(), log: vec![] }) } });
        count("seen", &|w| for x in &mut w.l { for d in &mut x.db { let mut r = d.row(&path(0)); r.seen = None; d.apply(Change { rows: [(path(0), r)].into(), head: d.head.clone(), log: vec![] }) } });
    }
    if std::env::var("SHOW").is_ok() { for (w, id) in s.todo.iter().rev().step_by(4001).take(100) { let _ = id; if w.quiet() { println!("{}", w.line()) } } }
    (match s.found.take() { Some(f) => Err(f), None => Ok(s.todo.is_empty() && s.busy == 0) }, s.seen.len(), s.tried)
}
impl Names for File {
    fn names(&mut self, f: Each) {
        let mut h = hash(self.c); let mut s = sig(self.n);
        f(Name::Version(&mut h)); f(Name::File(&mut s));
        (self.c, self.n) = (text(Some(h)), s.modified)
    }
}
