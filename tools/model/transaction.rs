// One transaction from sender to receiver, checked in every order of events.   rustc -O transaction.rs && ./transaction
//
// S sends batches, R writes a pack, flushes it once, swaps the files, records them, answers, and later makes a checkpoint.
// At any point: people edit on either laptop (also after a power cut, before recovery has run), the link breaks, or R loses
// power (also during recovery, more than once). A power cut keeps flushed data plus: some first part of the renames, some
// first part of the database commits, and any part of the file contents since the last flush.
//
// Checked in every state:  an edit made on R is never dropped; no version replaces one it was not based on; "both changed"
// appears only when both changed. Checked when nothing is left to do:  both laptops are equal, or a card is open.
// Left to prototypes/m5.rs: choices, git checkouts, wiped database, restored disk. Left to tools/powercut: real file systems.
use std::collections::{hash_map::DefaultHasher, HashSet};
use std::hash::{Hash, Hasher};

const P: usize = 5;                                                        // packs R can write in one run
const L: usize = 0; const A: usize = 2; const OFF: usize = 4; const SAV: usize = 6; const REL: usize = 8; const PK: usize = 9;   // variables on R's disk
const N: usize = PK + P; const O: usize = N + 2 * P; const D: usize = O + 2 * P; const VARS: usize = D + 2 * P;
type Vars = [u8; VARS];
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)] enum Kind { Meta, Db, Data }
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)] struct Item { on: bool, c: u8, replaces: u8 }      // replaces: bits of contents
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)] struct Pack { it: [Item; 2], base: [u8; 2] }
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)] enum Ans { No, Yes, Held }
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Pc { Boot, Fix(u8), FixRow, FixFlush, Idle, Pack, Flush, Prep, Out(u8), In(u8), Row, Answer, CpFlush, CpRow, CpFree }
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct W {
    dur: Vars, pend: Vec<(Kind, Vec<(u8, u8)>)>, packs: [Pack; P], used: u8, pc: Pc, cur: u8, refuse: [bool; 2],
    rhold: [u8; 2], ask: [bool; 2], lost: [bool; 2], sent: [u8; 2], acked: [u8; 2],                                       // R: their held version; a file that came back older than R's own records
    s: [u8; 2], sa: [u8; 2], soff: [u8; 2], shold: [bool; 2],              // S: files, agreed, offered since; S never loses power
    push: Option<[Item; 2]>, ans: Option<([Ans; 2], [u8; 2])>, wait: bool, // S to R
    up: Option<(u8, u8, u8)>, upans: Option<(u8, u8, bool)>, upwait: bool, first: bool, // R to S: one file; whether S sent push before upans
    parent: [[u8; 8]; 2], left: [u8; 4],                                   // truth; edits S, edits R, power cuts, link cuts still allowed
}
#[derive(Clone, Copy, Default)] struct Bug { noflush: bool, early: bool, blind: bool, forget: bool, nobase: bool, nocheck: bool, noprep: bool, nodup: bool, nooffer: bool, noask: bool, guess: bool, clean: bool, noknown: bool }

fn bit(c: u8) -> u8 { 1 << c }
impl W {
    fn view(&self) -> Vars { let mut v = self.dur; for (_, op) in &self.pend { for &(k, x) in op { v[k as usize] = x } } v }
    fn put(&mut self, k: Kind, op: &[(usize, u8)]) { self.pend.push((k, op.iter().map(|&(a, b)| (a as u8, b)).collect())) }
    fn flush(&mut self, f: impl Fn(&(Kind, Vec<(u8, u8)>)) -> bool) {
        let mut rest = vec![]; for x in std::mem::take(&mut self.pend) { if f(&x) { for &(k, v) in &x.1 { self.dur[k as usize] = v } } else { rest.push(x) } } self.pend = rest;
    }
    fn from(&self, i: usize, old: u8, new: u8) -> bool { let mut c = new; loop { if c == old { return true } if c <= 1 { return false } c = self.parent[i][c as usize] } }   // new is old or was made from it
    fn known(&self, i: usize, old: u8, new: u8) -> bool { self.from(i, old, new) && (old < 4 || self.sent[i] & bit(old) != 0) }                 // the same, as far as Syncia has recorded it
    fn torn(&self, v: &Vars, i: usize) -> bool {                              // the name is there, the content never reached the disk
        let of = |d: u8| (0..self.used as usize).any(|p| self.packs[p].it[i].on && self.packs[p].it[i].c == v[L + i] && v[D + 2 * p + i] == d && v[PK + p] == 1);
        v[L + i] != 0 && of(0) && !of(1)
    }
    fn hold(&mut self, i: usize, theirs: u8, at_r: bool) -> Result<(), String> {
        let (r, s) = (if at_r { self.view()[L + i] } else { theirs }, if at_r { theirs } else { self.s[i] });
        if (self.from(i, r, s) || self.from(i, s, r)) && !(self.lost[i] && r >= 4) {         // after a power cut Syncia may ask about an edit it had not recorded
            return Err(format!("false conflict on file {i}: R {r}, S {s}")) }
        if at_r { self.rhold[i] = theirs } else { self.shold[i] = true } Ok(())
    }
    fn unreleased(&self, v: &Vars) -> Vec<usize> { (0..self.used as usize).filter(|&p| v[PK + p] == 1 && p as u8 >= v[REL]).collect() }
}

// R's next step on its own. None: nothing to do.
fn step(w: &W, b: Bug) -> Option<Result<W, String>> {
    let mut n = w.clone(); let v = w.view(); let p = w.cur as usize;
    let r = (|| -> Result<bool, String> {
        match w.pc {
            Pc::Boot => n.pc = Pc::Fix(0),
            Pc::Fix(2) => n.pc = if b.forget { Pc::CpRow } else { Pc::FixRow },
            Pc::Fix(i) => {
                let i = i as usize; n.pc = Pc::Fix(i as u8 + 1); let live = v[L + i];
                let recorded = if v[OFF + i] != 0 { 7 - v[OFF + i].leading_zeros() as u8 } else { v[A + i] };       // the newest content R's database knows of
                if let Some(&q) = w.unreleased(&v).iter().filter(|&&q| w.packs[q].it[i].on).last() {
                    let (c, base) = (w.packs[q].it[i].c, w.packs[q].base[i]); let (new, old) = (N + 2 * q + i, O + 2 * q + i);
                    let done = if b.noprep { v[old] != 0 } else { v[old] != 0 && v[new] == 0 };
                    let ours = w.unreleased(&v).iter().any(|&x| w.packs[x].it[i].on && (w.packs[x].it[i].c == live || w.packs[x].base[i] == live));
                    if live == c && !w.torn(&v, i) { }
                    else if live == 0 || w.torn(&v, i) || live == base || ours || !b.noknown && (w.known(i, live, c) || live != recorded && w.known(i, live, recorded)) || b.blind {                   // finish it from the pack
                        n.put(Kind::Data, &[(D + 2 * q + i, 1)]);
                        let keep = live != 0 && !w.torn(&v, i); let free = v[old] == 0;
                        n.put(Kind::Meta, &[(L + i, c), (old, if keep && free { live } else { v[old] }), (new, 0), (SAV + i, v[SAV + i] | if keep && !free { bit(live) } else { 0 })]);
                    } else if done || b.nobase { }                                                            // an edit of the new version
                    else { n.put(Kind::Db, &[(A + i, base)]); if n.rhold[i] == 0 { n.hold(i, c, true)? } return Ok(true) }   // an edit of the old version
                    if recorded != c && w.from(i, c, recorded) { n.ask[i] = !b.noask && live != recorded }      // the database already knew a newer content: leave its record, it is needed after another power cut
                    else { n.put(Kind::Db, &[(A + i, c), (OFF + i, 0)]) }
                } else if live != recorded { n.ask[i] = !b.noask }     // a program's own unflushed save was lost; an edit made since then was not based on it
            }
            Pc::FixRow => n.pc = Pc::FixFlush,
            Pc::FixFlush => { n.flush(|_| true); n.pc = Pc::CpRow }
            Pc::Idle => {
                if w.pend.iter().any(|x| x.0 != Kind::Data) || !w.unreleased(&v).is_empty() { n.pc = Pc::CpFlush; return Ok(true) }
                return Ok(false)
            }
            Pc::Pack => {
                n.put(Kind::Data, &[(PK + p, 1)]); n.pc = Pc::Flush; }
            Pc::Flush => { if !b.noflush { n.flush(|x| x.0 == Kind::Data && x.1[0].0 as usize == PK + p) } n.pc = Pc::Prep }
            Pc::Prep => { for i in 0..2 { if w.packs[p].it[i].on { let c = w.packs[p].it[i].c; n.put(Kind::Data, &[(D + 2 * p + i, 1)]); n.put(Kind::Meta, &[(N + 2 * p + i, c)]) } } n.pc = Pc::Out(0) }
            Pc::Out(2) => n.pc = Pc::Row,
            Pc::Out(i) => {
                let i = i as usize; n.pc = Pc::Out(i as u8 + 1); if !w.packs[p].it[i].on { return Ok(true) }
                if v[L + i] != w.packs[p].base[i] && !b.nocheck { n.refuse[i] = true; if b.clean { n.put(Kind::Meta, &[(N + 2 * p + i, 0)]) } n.hold(i, w.packs[p].it[i].c, true)?; return Ok(true) }  // found out after taking it out, then put back
                n.put(Kind::Meta, &[(L + i, 0), (O + 2 * p + i, v[L + i])]); n.pc = Pc::In(i as u8);
            }
            Pc::In(i) => {
                let i = i as usize; n.pc = Pc::Out(i as u8 + 1); let c = w.packs[p].it[i].c;
                if v[L + i] != 0 { n.refuse[i] = true; if b.clean { n.put(Kind::Meta, &[(N + 2 * p + i, 0)]) } n.hold(i, c, true)?; return Ok(true) }      // somebody saved in between; the new file stays in its slot as the mark
                if !w.from(i, v[O + 2 * p + i], c) { return Err(format!("lost update: {c} replaces {} on R", v[O + 2 * p + i])) }
                n.put(Kind::Meta, &[(L + i, c), (N + 2 * p + i, 0)]);
            }
            Pc::Row => { for i in 0..2 { if w.packs[p].it[i].on && !w.refuse[i] { n.put(Kind::Db, &[(A + i, w.packs[p].it[i].c), (OFF + i, 0)]) } } n.pc = Pc::Answer }
            Pc::Answer => {
                let a = [0, 1].map(|i| if !w.packs[p].it[i].on { if w.rhold[i] != 0 { Ans::Held } else { Ans::No } } else if w.refuse[i] { Ans::Held } else { Ans::Yes });
                if w.wait && w.push.is_none() && w.ans.is_none() { n.ans = Some((a, w.packs[p].it.map(|x| x.c))) } n.pc = Pc::Idle; }
            Pc::CpFlush => { if !b.early { n.flush(|_| true) } n.pc = Pc::CpRow }
            Pc::CpRow => { let u = w.used; n.put(Kind::Db, &[(REL, u)]); n.flush(|x| x.0 == Kind::Db); n.pc = Pc::CpFree }
            Pc::CpFree => {                                                // displaced files go to history
                for q in 0..w.used as usize { for i in 0..2 { let o = O + 2 * q + i; let x = n.view(); if x[o] != 0 { n.put(Kind::Meta, &[(SAV + i, x[SAV + i] | bit(x[o])), (o, 0)]) } } }
                n.flush(|_| true); n.pc = Pc::Idle }
        }
        Ok(true)
    })();
    match r {
        Err(e) => Some(Err(e)), Ok(false) => None,
        Ok(true) => {
            let after = n.view(); let kept = |i: usize, c: u8| after[L + i] == c || after[SAV + i] & bit(c) != 0 || (0..P).any(|q| after[O + 2 * q + i] == c);
            for i in 0..2 { let mut had = vec![v[L + i]]; for q in 0..P { had.push(v[O + 2 * q + i]) } for c in 4..8 { if v[SAV + i] & bit(c) != 0 { had.push(c) } }
                for c in had { if c >= 4 && !kept(i, c) { return Some(Err(format!("edit {c} of file {i} dropped at {:?}", w.pc))) } } }
            Some(Ok(n))
        }
    }
}

fn next(w: &W, b: Bug) -> Vec<(String, Result<W, String>)> {
    let mut out: Vec<(String, Result<W, String>)> = vec![]; let v = w.view(); let mut work = false;
    if let Some(r) = step(w, b) { work = true; out.push((format!("R {:?}", w.pc), r)) }
    let idle = w.pc == Pc::Idle;
    // S was told "done": from then on R has that version or something made from it, or says that it must ask
    if idle { for i in 0..2 { if !w.from(i, w.acked[i], v[L + i]) && !w.ask[i] && w.rhold[i] == 0 { return vec![("idle".into(), Err(format!("confirmed content {} of file {i} rolled back to {} without a word", w.acked[i], v[L + i])))] } } }
    // S offers everything it changed
    let mine = [0, 1].map(|i| w.s[i] != w.sa[i] && !w.shold[i]);
    if !w.wait && (mine[0] || mine[1]) {
        let mut n = w.clone(); n.push = Some([0, 1].map(|i| if mine[i] { Item { on: true, c: w.s[i], replaces: bit(w.sa[i]) | w.soff[i] } } else { Item::default() }));
        for i in 0..2 { if mine[i] { n.soff[i] |= bit(w.s[i]) } } n.wait = true; n.first = w.upans.is_none(); work = true; out.push(("S sends".into(), Ok(n))) }
    // first of all R asks about files that came back older than its records
    if idle && w.up.is_none() && w.upans.is_none() { if let Some(i) = (0..2).find(|&i| w.ask[i]) {
        let (live, theirs) = (v[L + i], w.s[i]); let mut n = w.clone(); n.ask[i] = false; work = true; n.push = None; n.ans = None; n.wait = false; let mut r = Ok(());
        if w.known(i, live, theirs) { n.put(Kind::Meta, &[(L + i, theirs), (SAV + i, v[SAV + i] | bit(live))]); n.put(Kind::Db, &[(A + i, theirs), (OFF + i, 0)]); n.sa[i] = theirs; n.soff[i] = 0 }
        else if b.guess && live != v[A + i] { }                          // believes that the edit was based on the recorded version
        else if live == theirs { n.put(Kind::Db, &[(A + i, theirs), (OFF + i, 0)]); n.sa[i] = theirs; n.soff[i] = 0 }
        else { r = n.hold(i, theirs, true) }
        out.push((format!("R asks about {i}"), r.map(|_| n))) } }
    // R judges it
    if let (Some(it), true, true, [false, false]) = (w.push, idle, w.upans.is_none() || w.first, w.ask) { if (w.used as usize) < P {
        let mut n = w.clone(); n.push = None; let mut pack = Pack::default(); let mut a = [Ans::No; 2]; let mut err = None; work = true;
        for i in 0..2 { if !it[i].on { continue } let (live, ag) = (v[L + i], v[A + i]);
            if ag == it[i].c && !b.nodup { a[i] = Ans::Yes }
            else if live == it[i].c { a[i] = Ans::Yes; n.put(Kind::Db, &[(A + i, live)]) }
            else if w.rhold[i] == 0 && it[i].replaces & bit(live) != 0 { pack.it[i] = it[i]; pack.base[i] = live }
            else { a[i] = Ans::Held; if let Err(e) = n.hold(i, it[i].c, true) { err = Some(e) } } }
        if pack.it[0].on || pack.it[1].on { n.packs[w.used as usize] = pack; n.cur = w.used; n.used += 1; n.refuse = [false; 2]; n.pc = Pc::Pack; } else { n.flush(|x| x.0 == Kind::Db); n.ans = Some((a, it.map(|x| x.c))) }
        out.push(("R judges".into(), err.map_or(Ok(n), Err))) } }
    if let (Some((a, c)), None) = (w.ans, w.up) { let mut n = w.clone(); n.ans = None; n.wait = false; work = true; let mut err = None;
        for i in 0..2 { match a[i] { Ans::Yes => if w.soff[i] & bit(c[i]) != 0 { n.acked[i] = c[i]; n.sa[i] = c[i]; n.soff[i] = 0 } Ans::Held => { if n.shold[i] { continue } let h = v[L + i]; if n.from(i, h, n.s[i]) || h == 0 { n.shold[i] = true } else if let Err(e) = n.hold(i, h, false) { err = Some(e) } } Ans::No => {} } }
        out.push(("S gets answer".into(), err.map_or(Ok(n), Err))) }
    // R offers its own edits
    if idle && !w.upwait && w.ask == [false; 2] { for i in 0..2 { let (live, ag) = (v[L + i], v[A + i]);
        if live != ag && live != 0 && w.rhold[i] == 0 { if live < 4 { out.push(("R offers".into(), Err(format!("R offers old content {live} of file {i} as an edit")))); continue }
            let mut n = w.clone(); let off = if b.nooffer { 0 } else { v[OFF + i] }; n.up = Some((i as u8, live, bit(ag) | off)); n.put(Kind::Db, &[(OFF + i, v[OFF + i] | bit(live))]); n.flush(|x| x.0 == Kind::Db); n.sent[i] |= bit(live); n.upwait = true; work = true; out.push((format!("R offers {i}"), Ok(n))) } } }
    if let Some((i, c, rep)) = w.up { let i = i as usize; let mut n = w.clone(); n.up = None; work = true; let mut r = Ok(()); let mut yes = true;
        if w.s[i] == c || w.sa[i] == c && w.s[i] != w.sa[i] { if w.s[i] == c { n.sa[i] = c } }
        else if rep & bit(w.s[i]) != 0 && !w.shold[i] { if !w.from(i, w.s[i], c) { r = Err(format!("lost update: {c} replaces {} on S", w.s[i])) } n.s[i] = c; n.sa[i] = c; n.soff[i] = 0 }
        else { yes = false; if !w.shold[i] { r = n.hold(i, c, false) } }
        n.upans = Some((i as u8, c, yes)); n.first = w.push.is_some(); out.push(("S judges".into(), r.map(|_| n))) }
    if let (Some((i, c, yes)), true) = (w.upans, idle && (w.push.is_none() || !w.first)) { let i = i as usize; let mut n = w.clone(); n.upans = None; n.upwait = false; work = true;
        if yes { if v[OFF + i] & bit(c) != 0 { n.put(Kind::Db, &[(A + i, c), (OFF + i, 0)]) } } else { n.rhold[i] = w.s[i] } out.push(("R gets answer".into(), Ok(n))) }
    if !work { for i in 0..2 { if w.torn(&v, i) { out.push(("quiet".into(), Err(format!("file {i} is damaged and nobody says so")))) } if v[L + i] != w.s[i] && !w.shold[i] && w.rhold[i] == 0 { out.push(("quiet".into(), Err(format!("file {i} differs and nobody says so: R {}, S {}", v[L + i], w.s[i])))) } } }
    // the world
    for i in 0..2 {
        if w.left[0] > 0 { let c = 2 + (2 - w.left[0]).min(1); let mut n = w.clone(); n.left[0] -= 1; n.parent[i][c as usize] = w.s[i]; n.s[i] = c; out.push((format!("edit on S {i}"), Ok(n))) }
        if w.left[1] > 0 { let c = 4 + (2 - w.left[1]).min(1); let mut n = w.clone(); n.left[1] -= 1; let seen = if v[L + i] != 0 { v[L + i] } else { (0..P).rev().map(|q| v[O + 2 * q + i]).find(|&x| x != 0).unwrap_or(1) };
            n.parent[i][c as usize] = seen; n.put(Kind::Meta, &[(L + i, c)]); if !w.torn(&v, i) { out.push((format!("edit on R {i} at {:?}", w.pc), Ok(n))) } } }
    let lose = |n: &mut W| { n.push = None; n.ans = None; n.wait = false; n.up = None; n.upans = None; n.upwait = false };
    if w.left[3] > 0 && (w.wait || w.upwait) { let mut n = w.clone(); n.left[3] -= 1; lose(&mut n); out.push(("link cut".into(), Ok(n))) }
    if w.left[2] > 0 {
        let of = |k: Kind| w.pend.iter().enumerate().filter(|x| x.1 .0 == k).map(|x| x.0).collect::<Vec<_>>(); let (m, d, x) = (of(Kind::Meta), of(Kind::Db), of(Kind::Data));
        for a in 0..=m.len() { for e in 0..=d.len() { for s in 0..1u32 << x.len() {
            let mut n = w.clone(); n.left[2] -= 1; lose(&mut n); n.pend.clear(); n.pc = Pc::Boot; n.rhold = [0; 2]; n.ask = [false; 2]; n.refuse = [false; 2]; n.cur = 0;
            for (j, (_, op)) in w.pend.iter().enumerate() { if m[..a].contains(&j) || d[..e].contains(&j) || x.iter().position(|&y| y == j).map_or(false, |y| s >> y & 1 == 1) { for &(k, val) in op { n.dur[k as usize] = val } } }
            n.lost = [true; 2];
            // numbers of packs that never became valid are used again; nothing can point to them
            out.push((format!("power cut at {:?}, kept {a}/{} renames {e}/{} commits contents {s:b}/{}", w.pc, m.len(), d.len(), x.len()), Ok(n))) } } }
    }
    out
}

fn run(name: &str, b: Bug, left: [u8; 4], cap: usize) {
    let mut dur = [0; VARS]; for i in 0..2 { dur[L + i] = 1; dur[A + i] = 1 }
    let w = W { dur, pend: vec![], packs: Default::default(), used: 0, pc: Pc::Idle, cur: 0, refuse: [false; 2], rhold: [0; 2], ask: [false; 2], lost: [false; 2], sent: [0; 2], acked: [1; 2], s: [1; 2], sa: [1; 2], soff: [0; 2], shold: [false; 2], push: None, ans: None, wait: false, up: None, upans: None, upwait: false, first: false, parent: [[0; 8]; 2], left };
    let h = |w: &W| { let mut a = DefaultHasher::new(); w.hash(&mut a); a.finish() };
    let mut seen = HashSet::new(); let mut trail: Vec<(u32, String)> = vec![(0, "start".into())]; seen.insert(h(&w)); let mut q = std::collections::VecDeque::from([(w, 0u32)]); let keep = std::env::args().any(|x| x == "v");
    while let Some((w, at)) = q.pop_front() {
        for (what, r) in next(&w, b) { match r {
            Err(e) => { println!("{name:8} {left:?}: FOUND after {} states: {e}", seen.len()); if keep { let mut a = at; let mut t = vec![what]; while a != 0 { t.push(trail[a as usize].1.clone()); a = trail[a as usize].0 } for x in t.iter().rev() { println!("        {x}") } println!("      {:?} s {:?} sa {:?} soff {:?} A,L {:?} off {:?} parents {:?}", w.pc, w.s, w.sa, w.soff, &w.view()[..4], &w.view()[4..6], w.parent) } return }
            Ok(n) => if seen.insert(h(&n)) { let id = if keep { trail.push((at, what)); trail.len() as u32 - 1 } else { 0 }; q.push_back((n, id)) } } }
        if seen.len() > cap { println!("{name:8} {left:?}: nothing in the first {} states (stopped there)", seen.len()); return }
    }
    println!("{name:8} {left:?}: nothing in all {} states", seen.len());
}
fn main() {
    let no = Bug::default();       // edits on S, edits on R, power cuts, link cuts
    let mut jobs = vec![];
    for left in [[1, 1, 2, 1], [2, 1, 1, 1], [2, 0, 2, 0], [1, 2, 1, 1], [1, 1, 3, 0], [2, 1, 2, 0]] { jobs.push(("correct", no, left)) }
    let l = [2, 1, 2, 1];
    for (name, b) in [("noflush", Bug { noflush: true, ..no }), ("early", Bug { early: true, ..no }), ("blind", Bug { blind: true, ..no }), ("forget", Bug { forget: true, ..no }), ("nobase", Bug { nobase: true, ..no }),
        ("nocheck", Bug { nocheck: true, ..no }), ("noprep", Bug { noprep: true, ..no }), ("nodup", Bug { nodup: true, ..no }), ("guess", Bug { guess: true, ..no }), ("clean", Bug { clean: true, ..no }), ("noask", Bug { noask: true, ..no }), ("noknown", Bug { noknown: true, ..no }), ("nooffer", Bug { nooffer: true, ..no })] { jobs.push((name, b, match name { "nooffer" => [0, 2, 0, 1], "early" => [2, 0, 1, 0], "guess" => [0, 2, 1, 0], "nocheck" => [1, 1, 0, 0], _ => l })) }
    // ./transaction 2 2 1 1 [states]   one bound of your own
    let own: Vec<usize> = std::env::args().skip(1).filter_map(|x| x.parse().ok()).collect();
    if own.len() >= 4 { return run("correct", no, [own[0] as u8, own[1] as u8, own[2] as u8, own[3] as u8], *own.get(4).unwrap_or(&20_000_000)) }
    let t: Vec<_> = jobs.into_iter().map(|(n, b, l)| std::thread::spawn(move || run(n, b, l, 6_000_000))).collect(); for x in t { x.join().unwrap() }
}
