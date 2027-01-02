//! Files, folders, open files, change reports and the disk's cache of one simulated computer. It only knows what was
//! seen on real ones; `conform` compares it with them.
use std::{cell::RefCell, collections::{BTreeMap, BTreeSet}, rc::Rc};

/// Why a call failed. Each system has its own number for it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Code { NoEntry, NotDir, Loop, Exists, NotEmpty, Access, Owner, Full, Broken, IsDir, Sharing, Again, Invalid, BadName, TooMany, Handle, NoPath, Folder, NotFolder, Cross, /** what Linux says, and Windows */ Other(i32, i32) }
use Code::*;
impl Code {
    pub fn number(self, windows: bool) -> i32 {
        let (linux, ntfs) = match self {
            NoEntry => (libc::ENOENT, 2),
            NotDir => (libc::ENOTDIR, 3),
            Loop => (libc::ELOOP, 1920),
            Exists => (libc::EEXIST, 183),
            NotEmpty => (libc::ENOTEMPTY, 145),
            Access | IsDir if windows => (0, 5),
            Access => (libc::EACCES, 5),
            Owner => (libc::EPERM, 5),
            Full => (libc::ENOSPC, 112),
            Broken => (libc::EIO, 1117),
            IsDir => (libc::EISDIR, 5),
            Sharing => (libc::EBUSY, 32),
            Again => (libc::EAGAIN, 996),
            Invalid => (libc::EINVAL, 87),
            BadName => (libc::EINVAL, 123),
            TooMany => (libc::ENOSPC, 8),
            Handle => (libc::EBADF, 5),
            NoPath => (libc::ENOENT, 3),
            Folder => (libc::EISDIR, 1), // reads or writes a folder
            NotFolder => (libc::ENOTDIR, 267),
            Cross => (libc::EXDEV, 17),
            Other(linux, ntfs) => (linux, ntfs),
        };
        if windows { ntfs } else { linux }
    }
}
pub type Res<T> = Result<T, Code>;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum What {
    /// The number of its content.
    File(u64),
    Dir(BTreeMap<Vec<u8>, u64>),
    Link(Vec<u8>),
}
#[derive(Clone, Debug)]
pub struct Node {
    pub what: What,
    pub len: u64,
    /// 0o777 as on Linux. Windows only asks whether the owner may read, write or enter.
    pub mode: u32,
    /// It belongs to the person who runs the programs.
    pub mine: bool,
    pub modified: i64,
    pub changed: i64,
    pub born: i64,
    /// Another one below a mounted disk.
    pub device: u32,
    /// OneDrive has its content, or the like: not an ordinary file, but there.
    pub away: bool,
}
type Nodes = BTreeMap<u64, Rc<Node>>;

#[derive(Default, Clone, Debug)]
struct Content {
    now: Vec<u8>,
    /// What a power cut leaves for certain.
    safe: Vec<u8>,
    /// Written since then, in order.
    pending: Vec<Write>,
    /// Handed to the disk, but maybe only in its own cache.
    handed: usize,
    /// When it was last written to.
    wrote: i64,
}
#[derive(Clone, Debug)]
enum Write { At(u64, Vec<u8>), Len(u64) }
impl Write {
    fn play(&self, to: &mut Vec<u8>) {
        match self {
            Write::Len(n) => to.resize(*n as usize, 0),
            Write::At(at, bytes) => {
                let end = *at as usize + bytes.len();
                if to.len() < end { to.resize(end, 0) }
                to[*at as usize..end].copy_from_slice(bytes)
            }
        }
    }
}
impl Content {
    /// What was written before the file became empty is gone in any case.
    fn write(&mut self, w: Write, now: i64) { if matches!(w, Write::Len(0)) { self.pending.clear(); self.handed = 0 } w.play(&mut self.now); self.pending.push(w); self.wrote = now }
    fn settle(&mut self, n: usize) { for w in self.pending.drain(..n) { w.play(&mut self.safe) } self.handed -= n.min(self.handed); }
}

pub const READ: u8 = 1;
pub const WRITE: u8 = 2;
pub const DELETE: u8 = 4;
#[derive(Clone, Debug)]
pub struct Opened {
    pub node: u64,
    pub access: u8,
    /// What others may do at the same time. Only Windows cares.
    pub share: u8,
    /// `Some(false)`: somebody waits to write.
    pub lease: Option<bool>,
    pub locked: bool,
    pub pos: u64,
    /// Only the name, not the content.
    pub path_only: bool,
    /// Opened by the person's programs, not by Syncia.
    pub person: bool,
    /// Written through this, and not reported yet: NTFS.
    pub late: bool,
}
/// The reports about changes that a program asked for.
#[derive(Clone, Default, Debug)]
pub struct Reports {
    /// Linux: the watched folders. Windows: one folder, with all below.
    pub dirs: BTreeMap<u64, i32>,
    pub queue: Vec<Report>,
    pub lost: bool,
    pub(crate) next: i32,
    /// Windows: the request that is under way, and where its answer goes.
    pub answer: Answer,
    pub buffer: (usize, usize),
}
/// The first change after a request ends it. The program may not see that yet; what comes later waits for the next one.
#[derive(Clone, Default, Debug)]
pub enum Answer { #[default] Open, Late(Vec<Report>), Seen(Vec<Report>), Gone }
impl Reports {
    fn add(&mut self, new: Report, windows: bool, late: bool) {
        if windows && matches!(self.answer, Answer::Open) { self.answer = if late { Answer::Late(vec![new]) } else { Answer::Seen(vec![new]) } } else if self.queue.last() != Some(&new) { self.queue.push(new) }
    }
    fn ready(&self, windows: bool) -> bool { if windows { matches!(self.answer, Answer::Seen(_) | Answer::Gone) } else { self.lost || !self.queue.is_empty() } }
    /// Too many at once.
    pub fn overflow(&mut self, windows: bool) { self.lost = true; self.queue.clear(); if windows { self.answer = Answer::Seen(vec![]) } }
}
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Report { pub dir: i32, pub name: Vec<u8>, pub how: How, pub folder: bool }
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum How { Created, Deleted, Left, Came, Written, Closed, Rights, Itself }
impl How { pub fn moved(self) -> bool { matches!(self, How::Created | How::Deleted | How::Left | How::Came) } }

#[derive(Clone, Debug)]
pub struct Computer {
    pub windows: bool,
    pub nodes: Nodes,
    content: BTreeMap<u64, Content>,
    pub open: BTreeMap<u32, Opened>,
    pub reports: BTreeMap<u32, Reports>,
    next: u64,
    /// The names as the disk may show them after a power cut: the first for certain, the last is the present.
    journal: Vec<Nodes>,
    /// Up to here it was flushed; the newest page of that can still be torn on NTFS.
    flushed: usize,
    /// Changes of names in one page of the journal of NTFS.
    pub page: usize,
    pub full: bool,
    /// Times are only so exact. 1: any two changes differ.
    pub grain: i64,
    pub boots: u32,
    /// No program runs here now.
    pub off: bool,
    pub most_dirs: usize,
    /// Windows answers late.
    pub late: bool,
    /// So many ns the clock of its programs lacks: on Linux it stands still while the computer sleeps.
    pub slept: i64,
    /// So many ns its clock is wrong. Files get such times.
    pub wrong: i64,
    /// How often anything looked at or changed something in the folder `counted` or below, or looked for reports.
    pub counted: Option<u64>,
    pub count: std::cell::Cell<u64>,
    /// How often its programs asked for the time of day.
    pub asked: std::cell::Cell<u64>,
    /// The commands of git that run.
    pub commands: Vec<u32>,
}
pub const TOP: u64 = 1;

pub fn lower(name: &[u8]) -> Vec<u8> { String::from_utf8_lossy(name).to_lowercase().into_bytes() }
pub fn names(path: &[u8]) -> impl Iterator<Item = &[u8]> { path.split(|&b| b == b'/').filter(|n| !n.is_empty()) }

impl Computer {
    pub fn new(windows: bool) -> Self {
        let top = Node { what: What::Dir(BTreeMap::new()), len: 0, mode: 0o755, mine: true, modified: 0, changed: 0, born: 0, device: 1, away: false };
        let nodes: Nodes = [(TOP, Rc::new(top))].into();
        Computer { windows, journal: vec![nodes.clone()], nodes, content: BTreeMap::new(), open: BTreeMap::new(), reports: BTreeMap::new(), next: 2, flushed: 0, page: 2, full: false, grain: if windows { 1_000_000 } else { 4_000_000 }, boots: 1, off: false, most_dirs: usize::MAX, late: false, slept: 0, wrong: 0, commands: vec![], counted: None, count: Default::default(), asked: Default::default() }
    }
    pub fn node(&self, id: u64) -> &Node { self.note(id); &self.nodes[&id] }
    /// Something looked at the reports or a lease.
    pub(crate) fn noted(&self) { self.count.set(self.count.get() + 1) }
    fn note(&self, id: u64) { if self.counted.is_some_and(|top| self.under(id, top)) { self.noted() } }
    fn edit(&mut self, id: u64) -> &mut Node { self.note(id); Rc::make_mut(self.nodes.get_mut(&id).unwrap()) }
    pub fn dir(&self, id: u64) -> Res<&BTreeMap<Vec<u8>, u64>> { match &self.node(id).what { What::Dir(d) => Ok(d), _ => Err(NotDir) } }
    /// Names were changed: a step of the journal.
    fn log(&mut self) { self.journal.push(self.nodes.clone()) }
    /// 100 ns on Windows, 1 ns on Linux.
    fn time(&self, now: i64) -> i64 { let now = now + self.wrong; let now = now - now % self.grain; if self.windows { now / 100 } else { now } }
    fn may(&self, id: u64, what: u32) -> bool { let n = self.node(id); let rights = if n.mine { n.mode >> 6 } else { n.mode }; rights & what == what }
    fn key(&self, dir: u64, name: &[u8]) -> Res<Option<Vec<u8>>> {
        let d = self.dir(dir)?;
        if d.contains_key(name) || !self.windows { return Ok(d.contains_key(name).then(|| name.to_vec())) }
        let small = lower(name);
        Ok(d.keys().find(|k| lower(k) == small).cloned())
    }
    pub fn child(&self, dir: u64, name: &[u8]) -> Res<u64> {
        if let What::Link(_) = self.node(dir).what { return Err(NotDir) }
        if matches!(self.node(dir).what, What::Dir(_)) && !self.windows && !self.may(dir, 1) { return Err(Access) }
        let key = self.key(dir, name)?.ok_or(NoEntry)?;
        Ok(self.dir(dir)?[&key])
    }
    /// Follows links on the way; the last one only if `follow`.
    pub fn find(&self, from: u64, path: &[u8], follow: bool) -> Res<u64> { self.find_deep(from, path, follow, 0) }
    fn find_deep(&self, from: u64, path: &[u8], follow: bool, deep: u32) -> Res<u64> {
        if deep > 8 { return Err(Loop) }
        let all: Vec<&[u8]> = names(path).collect();
        let mut at = from;
        for (i, name) in all.iter().enumerate() {
            if *name == b".." { at = self.parent(at).map_or(TOP, |p| p.0); continue }
            let next = self.child(at, name).map_err(|e| if self.windows && e == NoEntry && i + 1 < all.len() { NoPath } else { e })?;
            at = match &self.node(next).what {
                What::Link(to) if follow || i + 1 < all.len() => {
                    let from = if to.first() == Some(&b'/') { TOP } else { at };
                    self.find_deep(from, to, true, deep + 1)?
                }
                _ => next,
            }
        }
        Ok(at)
    }
    pub fn parent(&self, id: u64) -> Option<(u64, Vec<u8>)> {
        self.nodes.iter().find_map(|(&d, n)| match &n.what { What::Dir(all) => all.iter().find(|x| *x.1 == id).map(|x| (d, x.0.clone())), _ => None })
    }
    /// From the top; `None` if it has no name any more.
    pub fn path(&self, id: u64) -> Option<Vec<u8>> {
        self.note(id);
        let (mut at, mut out) = (id, vec![]);
        while at != TOP { let (dir, name) = self.parent(at)?; out = [b"/", &name[..], &out].concat(); at = dir }
        Some(out)
    }

    /// Reports.
    fn report(&mut self, dir: u64, name: &[u8], how: How, folder: bool) {
        if self.reports.is_empty() { return }
        if !self.windows {
            for r in self.reports.values_mut() { if let Some(&id) = r.dirs.get(&dir) {
                r.add(Report { dir: id, name: name.to_vec(), how, folder }, false, false)
            } }
            return;
        }
        if how == How::Closed { return }
        let late = self.late;
        let mut above = vec![(dir, name.to_vec())];
        while let Some((d, n)) = self.parent(above.last().unwrap().0) { let rest = [&n[..], b"/", &above.last().unwrap().1].concat(); above.push((d, rest)) }
        for r in self.reports.values_mut() { for (d, rel) in &above { if r.dirs.contains_key(d) {
            r.add(Report { dir: 0, name: rel.clone(), how, folder }, true, late)
        } } }
    }
    fn report_node(&mut self, id: u64, how: How) { if let Some((dir, name)) = self.parent(id) { let folder = matches!(self.node(id).what, What::Dir(_)); self.report(dir, &name, how, folder) } }
    /// A folder's entry changed, and its times. Windows often reports the folder too, but not always, so nobody may count on it.
    fn touch_dir(&mut self, dir: u64, now: i64) {
        let t = self.time(now);
        let n = self.edit(dir);
        (n.modified, n.changed) = (t, t);
    }
    pub fn watch(&mut self, id: u32, dir: u64) -> Res<i32> {
        self.noted();
        if !matches!(self.node(dir).what, What::Dir(_)) { return Err(NotDir) }
        if !self.may(dir, 4) { return Err(Access) }
        let most = self.most_dirs;
        let r = self.reports.get_mut(&id).ok_or(Broken)?;
        if let Some(&id) = r.dirs.get(&dir) { return Ok(id) }
        if r.dirs.len() >= most { return Err(TooMany) }
        r.next += 1;
        r.dirs.insert(dir, r.next);
        Ok(r.next)
    }

    /// Open files.
    pub fn open(&mut self, id: u32, node: u64, access: u8, share: u8, path_only: bool) -> Res<()> {
        let n = self.node(node);
        let folder = matches!(n.what, What::Dir(_));
        if !path_only {
            if access & READ != 0 && !self.may(node, 4) { return Err(Access) }
            if access & WRITE != 0 { if folder && !self.windows { return Err(IsDir) } if !self.may(node, 2) { return Err(Access) } }
        }
        if self.windows {
            let wants = access & (READ | WRITE | DELETE);
            // Whoever only asks for the name or the size bothers nobody.
            for h in self.open.values().filter(|h| h.node == node && h.access != 0 && wants != 0) {
                if wants & !h.share != 0 || h.access & !share != 0 { return Err(Sharing) }
            }
        } else if access & WRITE != 0 {
            let mut waits = false;
            for h in self.open.values_mut().filter(|h| h.node == node) { if let Some(l) = &mut h.lease { *l = false; waits = true } }
            if waits { return Err(Again) } // the caller has to wait
        }
        self.open.insert(id, Opened { node, access, share, lease: None, locked: false, pos: 0, path_only, person: false, late: false });
        Ok(())
    }
    pub fn close(&mut self, id: u32) {
        self.reports.remove(&id);
        let Some(h) = self.open.remove(&id) else { return };
        self.note(h.node); // others may move it now
        if h.late { self.report_node(h.node, How::Written) }
        if h.access & WRITE != 0 { self.report_node(h.node, How::Closed) }
        self.reap(h.node)
    }
    /// Without a name and not open: gone.
    fn reap(&mut self, id: u64) {
        if id == TOP || !self.nodes.contains_key(&id) || self.open.values().any(|h| h.node == id) || self.parent(id).is_some() { return }
        self.nodes.remove(&id);
        for r in self.reports.values_mut() { r.dirs.remove(&id); }
    }
    pub fn lease(&mut self, id: u32, on: bool) -> Res<()> {
        let h = self.open.get(&id).ok_or(Broken)?.clone();
        self.note(h.node);
        if on {
            if matches!(self.node(h.node).what, What::Dir(_)) { return Err(Invalid) }
            if !self.node(h.node).mine { return Err(Access) }
            if self.open.values().any(|x| x.node == h.node && x.access & WRITE != 0) { return Err(Again) }
        }
        self.open.get_mut(&id).unwrap().lease = on.then_some(true);
        Ok(())
    }
    pub fn lock(&mut self, id: u32) -> Res<()> {
        let node = self.open.get(&id).ok_or(Broken)?.node;
        if self.open.iter().any(|(i, h)| *i != id && h.node == node && h.locked) { return Err(Again) }
        self.open.get_mut(&id).unwrap().locked = true;
        Ok(())
    }

    /// Names.
    fn number(&mut self) -> u64 {
        self.next += 1;
        // ext4 uses the lowest number that is free, NTFS never the same again.
        if self.windows { self.next } else { (12..).find(|n| !self.nodes.contains_key(n)).unwrap() }
    }
    pub fn add(&mut self, dir: u64, name: &[u8], what: What, mode: u32, now: i64) -> Res<u64> {
        if !self.nodes.contains_key(&dir) { return Err(NoEntry) }
        if self.key(dir, name)?.is_some() { return Err(Exists) }
        if !self.may(dir, 3) { return Err(Access) }
        if self.parent(dir).is_none() && dir != TOP { return Err(NoEntry) }
        let id = self.number();
        let what = if let What::File(_) = what { self.next += 1; self.content.insert(self.next, Content::default()); What::File(self.next) } else { what };
        let (t, folder) = (self.time(now), matches!(what, What::Dir(_)));
        let len = if let What::Link(to) = &what { to.len() as u64 } else { 0 };
        self.nodes.insert(id, Rc::new(Node { what, len, mode, mine: true, modified: t, changed: t, born: now, device: self.node(dir).device, away: false }));
        self.put(dir, name, id);
        self.touch_dir(dir, now);
        self.report(dir, name, How::Created, folder);
        self.log();
        Ok(id)
    }
    fn put(&mut self, dir: u64, name: &[u8], id: u64) { if let What::Dir(d) = &mut self.edit(dir).what { d.insert(name.to_vec(), id); } }
    fn take(&mut self, dir: u64, name: &[u8]) { if let What::Dir(d) = &mut self.edit(dir).what { d.remove(name); } }
    fn may_remove(&self, id: u64) -> Res<()> {
        self.may_open(id, DELETE)
    }
    /// Whether every program that has it open shares this.
    pub fn may_open(&self, id: u64, what: u8) -> Res<()> {
        if self.windows && self.open.values().any(|h| h.node == id && h.access != 0 && h.share & what == 0) { return Err(Sharing) }
        Ok(())
    }
    pub fn remove(&mut self, dir: u64, name: &[u8], folder: bool, now: i64) -> Res<()> {
        let id = self.child(dir, name)?;
        let key = self.key(dir, name)?.unwrap();
        match &self.node(id).what {
            What::Dir(_) if !folder => return Err(IsDir),
            What::Dir(d) => { self.may_remove(id)?; if !d.is_empty() { return Err(NotEmpty) } }
            _ if folder => return Err(NotFolder),
            _ => {}
        }
        if !self.may(dir, 3) { return Err(Access) }
        self.may_remove(id)?;
        self.take(dir, &key);
        let t = self.time(now);
        self.edit(id).changed = t;
        self.touch_dir(dir, now);
        self.report(dir, &key, How::Deleted, folder);
        self.reap(id);
        self.log();
        Ok(())
    }
    /// Before Windows looks at the new name.
    fn may_move(&self, id: u64) -> Res<()> {
        self.may_remove(id)?;
        if matches!(self.node(id).what, What::Dir(_)) && self.open.values().any(|h| h.node != id && self.under(h.node, id)) { return Err(Access) }
        Ok(())
    }
    /// An empty disk appears in the place of this folder. Nothing is reported. Returns what was there.
    pub fn mount(&mut self, dir: u64, name: &[u8], now: i64) -> u64 {
        let (id, was) = (self.number(), self.child(dir, name).unwrap());
        let device = self.nodes.values().map(|n| n.device).max().unwrap() + 1;
        self.nodes.insert(id, Rc::new(Node { what: What::Dir(BTreeMap::new()), device, born: now, ..self.node(was).clone() }));
        self.put(dir, name, id);
        was
    }
    pub fn away(&mut self, id: u64) { self.edit(id).away = true }
    /// By their paths from the top.
    pub fn rename_paths(&mut self, from: &[u8], to: &[u8], replace: bool, now: i64) -> Res<()> {
        let place = |c: &Self, path: &[u8]| -> Res<(u64, Vec<u8>)> {
            let all: Vec<&[u8]> = names(path).collect();
            let (name, dir) = all.split_last().ok_or(Invalid)?;
            Ok((c.find(TOP, &dir.join(&b'/'), true).map_err(|e| if c.windows && e == NoEntry { NoPath } else { e })?, name.to_vec()))
        };
        let (a, an) = place(self, from)?;
        if self.windows {
            let id = self.child(a, &an)?;
            self.may_remove(id)?;
            let b = place(self, to)?.0;
            self.may_open(b, WRITE)?;
            self.may_move(id)?;
            if b == id { return Err(Invalid) }
            if self.under(b, id) { return Err(Access) }
            if self.dir(b).is_err() { return Err(Invalid) }
        }
        let (b, bn) = place(self, to)?;
        self.rename((a, &an), (b, &bn), replace, now)
    }
    /// `replace`: a file in the way goes.
    pub fn rename(&mut self, (a, from): (u64, &[u8]), (b, to): (u64, &[u8]), replace: bool, now: i64) -> Res<()> {
        if !self.windows { self.dir(b)?; }
        let id = self.child(a, from)?;
        let from = self.key(a, from)?.unwrap();
        if !self.nodes.contains_key(&b) || self.parent(b).is_none() && b != TOP { return Err(NoEntry) }
        if !self.may(a, 3) || !self.may(b, 3) { return Err(Access) }
        if self.node(id).device != self.node(b).device { return Err(Cross) }
        let folder = matches!(self.node(id).what, What::Dir(_));
        if !self.windows && self.under(b, id) { return Err(if !replace && self.key(b, to)?.is_some() { Exists } else { Invalid }) }
        let there = self.key(b, to)?.map(|k| (self.dir(b).unwrap()[&k], k));
        if let Some((old, key)) = &there {
            if *old != id {
                if !replace { return Err(Exists) }
                match &self.node(*old).what {
                    What::Dir(d) => { if !self.windows && self.under(id, *old) { return Err(NotEmpty) } if !folder { return Err(IsDir) } if self.windows && self.open.values().any(|h| h.node == *old && h.access != 0 && h.share & DELETE == 0) { return Err(Access) } if !d.is_empty() { return Err(NotEmpty) } }
                    _ => { if folder && !self.windows { return Err(NotDir) } if self.windows && self.open.values().any(|h| h.node == *old && (folder || h.access != 0 && h.share & DELETE == 0)) { return Err(Access) } }
                }
                if self.windows { self.report(b, key, How::Deleted, matches!(self.node(*old).what, What::Dir(_))) }
                self.take(b, key);
                self.reap(*old);
            } else if a == b && key == to { return if replace || self.windows { Ok(()) } else { Err(Exists) } } else if !self.windows { return Err(Exists) }
        }
        let mut up = Some(b);
        while let Some(d) = up { if d == id { return Err(Invalid) } up = self.parent(d).map(|p| p.0) }
        if self.windows { self.may_move(id)? }
        self.take(a, &from);
        self.report(a, &from, How::Left, folder);
        if !self.windows { self.report(id, b"", How::Itself, folder) }
        self.put(b, to, id);
        let t = self.time(now);
        self.edit(id).changed = t;
        self.touch_dir(a, now);
        if a != b { self.touch_dir(b, now) }
        self.report(b, to, How::Came, folder);
        self.log();
        Ok(())
    }
    pub fn under(&self, mut id: u64, top: u64) -> bool { loop { if id == top { return true } match self.parent(id) { Some((d, _)) => id = d, None => return false } } }
    pub fn rights(&mut self, id: u64, mode: u32, now: i64) -> Res<()> {
        if !self.node(id).mine { return Err(Owner) }
        let t = self.time(now);
        let n = self.edit(id);
        (n.mode, n.changed) = (mode, t);
        self.report_node(id, How::Rights);
        self.log();
        Ok(())
    }
    pub fn own(&mut self, id: u64, mine: bool, now: i64) { let t = self.time(now); let n = self.edit(id); (n.mine, n.changed) = (mine, t); self.report_node(id, How::Rights); self.log() }
    /// A program gives it this time, as when it comes from an archive.
    pub fn date(&mut self, id: u64, modified: i64, now: i64) { let (m, t) = (if self.windows { modified / 100 } else { modified }, self.time(now)); let n = self.edit(id); (n.modified, n.changed) = (m, t) }
    pub fn touch(&mut self, id: u64, now: i64) { let t = self.time(now); let n = self.edit(id); (n.modified, n.changed) = (t, t) }

    /// Content.
    pub fn bytes(&self, id: u64) -> &[u8] { match self.node(id).what { What::File(c) => &self.content[&c].now, _ => &[] } }
    fn write(&mut self, id: u64, w: Write, now: i64) -> Res<()> {
        let What::File(c) = self.node(id).what else { return Err(IsDir) };
        let len = self.node(id).len;
        let new = match &w { Write::At(at, b) => len.max(at + b.len() as u64), Write::Len(n) => *n };
        if self.full && new > len { return Err(Full) }
        let mut c = c;
        // Who sees the old length after a power cut also sees what was there.
        if new < len {
            let now = self.content[&c].clone();
            self.next += 1;
            c = self.next;
            self.content.insert(c, now);
            self.edit(id).what = What::File(c)
        }
        self.content.get_mut(&c).unwrap().write(w, now);
        let t = self.time(now);
        let n = self.edit(id);
        (n.len, n.modified, n.changed) = (new, t, t);
        if new != len { self.log() }
        Ok(())
    }
    pub fn write_at(&mut self, h: u32, at: u64, bytes: &[u8], now: i64) -> Res<()> {
        let handle = self.open.get(&h).ok_or(Broken)?.clone();
        if handle.access & WRITE == 0 { return Err(Handle) }
        if matches!(self.node(handle.node).what, What::Dir(_)) { return Err(Folder) }
        if bytes.is_empty() { return Ok(()) }
        self.write(handle.node, Write::At(at, bytes.to_vec()), now)?;
        self.written(h);
        Ok(())
    }
    pub fn set_len(&mut self, h: u32, len: u64, now: i64) -> Res<()> {
        let handle = self.open.get(&h).ok_or(Broken)?.clone();
        if handle.access & WRITE == 0 { return Err(if self.windows { Access } else { Invalid }) }
        if matches!(self.node(handle.node).what, What::Dir(_)) { return Err(Invalid) }
        let other = self.node(handle.node).len != len;
        if other { self.write(handle.node, Write::Len(len), now)? }
        // On Windows this also tells at once of what was written before.
        let late = self.open.values_mut().filter(|o| o.node == handle.node).fold(false, |all, o| std::mem::take(&mut o.late) | all);
        if other || late { self.report_node(handle.node, How::Written) }
        Ok(())
    }
    fn written(&mut self, h: u32) {
        if self.windows { self.open.get_mut(&h).unwrap().late = true } else { let id = self.open[&h].node; self.report_node(id, How::Written) }
    }
    /// What was answered late is seen now.
    pub fn answer(&mut self) { for r in self.reports.values_mut() { if let Answer::Late(x) = &mut r.answer { r.answer = Answer::Seen(std::mem::take(x)) } } }
    /// NTFS gets around to telling of what was written through open files.
    pub fn catch_up(&mut self) { let late: BTreeSet<u64> = self.open.values().filter(|h| h.late).map(|h| h.node).collect(); for id in late { self.catch_up_on(id) } }
    pub fn catch_up_on(&mut self, id: u64) { let late = self.open.values_mut().filter(|o| o.node == id).fold(false, |all, o| std::mem::take(&mut o.late) | all); if late { self.report_node(id, How::Written) } }

    /// The disk. `through`: it empties its own cache too.
    pub fn flush(&mut self, id: u64, through: bool, now: i64) {
        // What is two minutes old the system wrote by itself. Whether the disk still has it in its cache is another matter.
        for c in self.content.values_mut() { if now - c.wrote > 120_000_000_000 { c.handed = c.pending.len(); if !self.windows { let n = c.handed; c.settle(n) } } }
        if let What::File(c) = self.node(id).what { let c = self.content.get_mut(&c).unwrap(); c.handed = c.pending.len(); if through || !self.windows { let n = c.handed; c.settle(n) } }
        if through && self.windows { self.empty_cache() }
        if !through && self.windows { return }
        self.flush_names()
    }
    /// The disk writes what it has in its cache.
    pub fn empty_cache(&mut self) { for c in self.content.values_mut() { let n = c.handed; c.settle(n) } }
    pub fn flush_all(&mut self) { for c in self.content.values_mut() { let n = c.pending.len(); c.settle(n) } self.flush_names() }
    fn flush_names(&mut self) {
        self.flushed = self.journal.len() - 1;
        let sure = if self.windows { self.flushed.saturating_sub(self.page) } else { self.flushed };
        self.journal.drain(..sure);
        self.flushed -= sure;
        let used: Vec<u64> = self.journal.iter().flat_map(|n| n.values()).filter_map(|n| if let What::File(c) = n.what { Some(c) } else { None }).collect();
        self.content.retain(|c, _| used.contains(c))
    }
    /// Nothing is under way any more: for the start of a run.
    pub fn settle(&mut self) { self.flush_all(); self.journal = vec![self.nodes.clone()]; self.flushed = 0 }
    /// Two disks with the same number hold the same, with the same times.
    pub fn looks(&self) -> u64 {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut h = DefaultHasher::new();
        for (id, n) in &self.nodes {
            (id, n.len, n.mode, n.mine, n.modified, n.changed, n.born, n.device, n.away).hash(&mut h);
            match &n.what { What::File(c) => self.content[c].now.hash(&mut h), What::Dir(d) => d.hash(&mut h), What::Link(to) => to.hash(&mut h) }
        }
        h.finish()
    }
    /// How many states of the names a power cut could leave.
    pub fn states(&self) -> usize { self.journal.len() }
    /// The power goes. `names`: which of these states; `keep` says for each block that was not flushed whether it is there.
    pub fn cut(&mut self, names: usize, mut keep: impl FnMut() -> bool) {
        self.nodes = self.journal.swap_remove(names);
        let mut nodes = std::mem::take(&mut self.nodes);
        let mut content = std::mem::take(&mut self.content);
        for n in nodes.values_mut() { if let What::File(id) = n.what {
            let c = content.remove(&id).unwrap();
            let mut left = c.safe;
            // ext4 chooses blocks for new content only when it writes it, seconds later. Until then the file is on the disk with its
            // old length, even if it was renamed since.
            if !self.windows && !c.pending.is_empty() && n.len > left.len() as u64 && !keep() {
                let n = Rc::make_mut(n);
                n.len = left.len() as u64;
                self.content.insert(id, Content { now: left.clone(), safe: left, ..Content::default() });
                continue
            }
            for w in &c.pending { match w {
                Write::Len(_) => { let _ = keep(); w.play(&mut left) }
                // ext4 writes the content of a file that grew before it writes the new length.
                Write::At(at, bytes) if !self.windows && *at + bytes.len() as u64 > left.len() as u64 && n.len > left.len() as u64 => { let _ = keep(); w.play(&mut left) }
                Write::At(at, bytes) => { let mut from = 0; while from < bytes.len() { let pos = *at as usize + from; let n = (4096 - pos % 4096).min(bytes.len() - from); if keep() { Write::At(pos as u64, bytes[from..from + n].to_vec()).play(&mut left) } from += n } }
            } }
            left.resize(n.len as usize, 0);
            self.content.insert(id, Content { now: left.clone(), safe: left, ..Content::default() });
        } }
        self.nodes = nodes;
        self.open.clear();
        self.reports.clear();
        self.commands.clear();
        self.journal = vec![self.nodes.clone()];
        self.flushed = 0;
        self.boots += 1;
        // Files that were deleted but still open.
        let gone: Vec<u64> = self.nodes.keys().copied().filter(|&n| n != TOP && self.parent(n).is_none()).collect();
        for n in gone { self.reap(n) }
    }
}

/// What happens to a call of the program.
pub enum Verdict { Go, Fail(Code) }
type Hook = Rc<dyn Fn(usize, &'static str) -> Verdict>;
type Task = (usize, Box<dyn FnMut() -> bool>);
#[derive(Default)]
pub struct World {
    pub all: Vec<Computer>,
    /// ns since 1970.
    pub now: i64,
    next: u32,
    hook: Option<Hook>,
    tasks: Vec<Task>,
    random: u64,
    woken: Option<usize>,
}
thread_local! { static WORLD: RefCell<World> = RefCell::default(); static ON: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
pub fn world<T>(f: impl FnOnce(&mut World) -> T) -> T { WORLD.with_borrow_mut(f) }
/// A new world.
pub fn start(windows: &[bool], seed: u64) {
    let tasks = world(|w| std::mem::take(&mut w.tasks));
    drop(tasks);
    world(|w| *w = World { all: windows.iter().map(|&x| Computer::new(x)).collect(), now: 1_800_000_000_000_000_000 + (seed as i64 / 2) % 400 * 10_000, next: 0, hook: None, tasks: vec![], random: seed, woken: None })
}
/// Nothing runs any more. Files that are still open are closed later without effect.
pub fn stop() { let tasks = world(|w| std::mem::take(&mut w.tasks)); drop(tasks) }
pub fn hook(f: Option<Hook>) { world(|w| w.hook = f) }
pub fn computer<T>(m: usize, f: impl FnOnce(&mut Computer, i64) -> T) -> T { world(|w| { w.now += 1000; let now = w.now; f(&mut w.all[m], now) }) }
pub fn handle() -> u32 { world(|w| { w.next += 1; w.next }) }
pub fn random() -> u64 { world(|w| { w.random = w.random.wrapping_add(0x9E37_79B9_7F4A_7C15); let mut z = w.random; z = (z ^ z >> 30).wrapping_mul(0xBF58_476D_1CE4_E5B9); z = (z ^ z >> 27).wrapping_mul(0x94D0_49BB_1331_11EB); z ^ z >> 31 }) }
/// Whose program runs now.
pub fn on<T>(m: usize, f: impl FnOnce() -> T) -> T { let was = ON.replace(m); let r = f(); ON.set(was); r }
pub fn me() -> usize { ON.get() }
/// Every call of the program to its system passes here, and there anything may happen before it.
pub fn call<T>(name: &'static str, f: impl FnOnce(&mut Computer, i64) -> Res<T>) -> std::io::Result<T> {
    let m = me();
    let (hook, windows) = world(|w| (w.hook.clone(), w.all[m].windows));
    let verdict = hook.map_or(Verdict::Go, |h| h(m, name));
    let r = match verdict {
        _ if world(|w| w.all[m].off) => Err(Broken),
        Verdict::Fail(code) => Err(code),
        Verdict::Go => world(|w| { w.now += 10_000; let now = w.now; f(&mut w.all[m], now) }),
    };
    r.map_err(|c| std::io::Error::from_raw_os_error(c.number(windows)))
}
pub fn pause(time: std::time::Duration) { world(|w| w.now += time.as_nanos() as i64) }
/// The other thread of the program: `turn` runs whenever there are reports, until it says no.
pub fn background(turn: impl FnMut() -> bool + 'static) { let m = me(); world(|w| w.tasks.push((m, Box::new(turn)))) }
pub fn wake(m: usize) { world(|w| w.woken = Some(m)) }
/// Lets it run, if there is something for it.
pub fn run_background(m: usize) {
    let due: Vec<Task> = world(|w| {
        let c = &w.all[m];
        if w.woken != Some(m) && !c.reports.values().any(|r| r.ready(c.windows)) { return vec![] }
        w.woken = None;
        let (due, rest) = std::mem::take(&mut w.tasks).into_iter().partition(|t: &Task| t.0 == m);
        w.tasks = rest;
        due
    });
    for (m, mut turn) in due { if on(m, &mut turn) { world(|w| w.tasks.push((m, turn))) } }
}
/// The program ended.
pub fn end_background(m: usize) { let gone = world(|w| { let (gone, stay) = std::mem::take(&mut w.tasks).into_iter().partition(|t: &Task| t.0 == m); w.tasks = stay; gone }); drop::<Vec<Task>>(gone) }
