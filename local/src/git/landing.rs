//! Putting a checkout in place, or a branch, a tag, the stash or settings. Git is locked out meanwhile. A checkout goes by a
//! journal: after a crash it is carried out to the end before anything else, so what is there is the old one or the new one.
use super::{format::*, ignored::Ignored, state::*, worktrees::Link};
use crate::{files::{self, Kind, Lease, Renamed}, os::{self, thread, time::Instant}, place::{date, Place}, Error, Result, WINDOWS};
use std::{collections::{HashMap, HashSet}, time::Duration};
use syncia_core::{At, Hash, Moved, Path, Sig};

const WAITS: &str = "it waits until both laptops have the same .synciaignore";
/// What is in a lock of ours.
const MINE: &[u8] = b"syncia\n";
/// Git usually needs its lock for some milliseconds.
const PATIENCE: Duration = Duration::from_secs(1);
/// So long a git command that has already read the index is waited for.
const LAST_WAIT: Duration = Duration::from_secs(2);

/// One file: what is there, and what comes.
#[derive(serde::Serialize, serde::Deserialize)]
struct Swap {
    path: Vec<u8>,
    old: Option<Hash>,
    new: Option<(Kind, Hash)>,
}
/// One of git's own files.
#[derive(serde::Serialize, serde::Deserialize)]
struct Point {
    path: Vec<u8>,
    old: Option<Vec<u8>>,
    new: Option<Vec<u8>>,
}
#[derive(serde::Serialize, serde::Deserialize)]
struct Journal {
    dir: Vec<u8>,
    swaps: Vec<Swap>,
    /// In this order.
    points: Vec<Point>,
    /// The whole repository goes.
    gone: bool,
    /// It is a worktree.
    link: Option<Link>,
}
fn sealed(j: &Journal) -> Result<Vec<u8>> {
    let bytes = postcard::to_stdvec(j)?;
    Ok([blake3::hash(&bytes).as_bytes(), &bytes[..]].concat())
}
fn opened(bytes: &[u8]) -> Option<Journal> {
    let (sum, bytes) = bytes.split_at_checked(32)?;
    (sum == blake3::hash(bytes).as_bytes()).then(|| postcard::from_bytes(bytes).ok()).flatten()
}
/// Where all of one item is: its journal, and the files that it replaced.
#[derive(Clone, Copy)]
struct Slot(u64, u32);
impl Slot {
    fn file(&self, end: &str) -> Vec<u8> {
        format!("work/{}/{}.{end}", self.0, self.1).into_bytes()
    }
    fn out(&self, k: usize) -> Vec<u8> {
        self.file(&format!("d/{k}"))
    }
}
/// A file on its way, beside the synced folder: `large.rs`.
pub(crate) fn staged(path: &[u8], hash: &Hash) -> Vec<u8> {
    format!("large/{}-{}", &blake3::hash(path).to_hex()[..32], blake3::Hash::from(hash.0).to_hex()).into_bytes()
}

/// A lock that is ready.
fn spare(n: usize) -> Vec<u8> {
    format!("repos/lock{n}").into_bytes()
}

impl Place {
    /// `rename` for what is no file.
    pub(crate) fn move_item(&mut self, from: &At, to: &At) -> Result<Moved> {
        if self.options.read_only {
            return Ok(Moved::Busy);
        }
        let r = match (from, to) {
            (At::Live(path), At::Old(no, i)) => self.take_out(path, Slot(*no, *i)),
            (At::New(no, i), At::Live(path)) => self.put_in(path, Slot(*no, *i)),
            (At::Old(no, i), At::Live(path)) => self.put_back(path, Slot(*no, *i)),
            _ => Ok(Moved::No),
        };
        match r {
            Err(e) if e.one_file => Ok(Moved::Busy),
            r => r,
        }
    }
    fn fresh(&mut self, path: &Path) -> Result<Option<(Sig, Hash, Vec<u8>)>> {
        let dir = item(path.bytes()).unwrap().0;
        if self.watch_is_off() {
            self.repos.get_mut(dir).into_iter().for_each(|r| r.touch(None))
        }
        let Some((seen, _)) = self.virtual_file(path.bytes())? else { return Ok(None) };
        let bytes = self.content(path.bytes()).unwrap_or_default();
        Ok(seen.sig.map(|sig| (sig, seen.hash, bytes)))
    }
    /// The old version is written down. The live one stays until the new one comes, or goes now if there is none.
    fn take_out(&mut self, path: &Path, slot: Slot) -> Result<Moved> {
        let Some((sig, hash, bytes)) = self.fresh(path)? else { return Ok(Moved::No) };
        self.side.write(&slot.file("old"), &bytes, Kind::File)?;
        if self.side.stat(&slot.file("new"))?.is_none() {
            use syncia_core::Disk;
            let base = self.pack(slot.0).and_then(|p| p.items.get(slot.1 as usize)?.base);
            let (dir, what) = item(path.bytes()).unwrap();
            if what == Item::Checkout && self.has_more(dir, &bytes)? {
                self.side.remove(&slot.file("old"))?;
                return Ok(Moved::Busy);
            }
            let done = base == Some(hash) && match what {
                Item::Checkout => self.land(dir, slot, None)?,
                _ => self.land_one(path, dir, &what, slot, None)?,
            };
            if !done {
                self.side.remove(&slot.file("old"))?;
                return Ok(Moved::Busy);
            }
        }
        Ok(Moved::Done(Some(sig)))
    }
    /// The repository is deleted on the other laptop, which never had some of its branches. The next look sees them as a change.
    fn has_more(&mut self, dir: &[u8], bytes: &[u8]) -> Result<bool> {
        let (refs, trees) = self.repos.get(dir).map(|r| (r.refs.clone(), r.trees.clone())).unwrap_or_default();
        let mut names = vec![];
        // Nor of its worktrees.
        for tree in trees {
            let row = tree.dir.as_ref().map(|d| self.records.row(&Path::new(&join(d, b".git")))).transpose()?;
            if row.is_none_or(|r| r.here().is_none() || r.agreed != Some(r.here())) {
                names.push([b"worktree ", tree.at.as_bytes()].concat())
            }
        }
        for (name, text) in refs {
            let here = Hash(*blake3::hash(&text).as_bytes());
            // Or it had it open.
            let open = self.agreed_tip(dir, &[b"ref: ", &name[..]].concat())?.is_some_and(|tip| text == format!("{tip}\n").as_bytes());
            if !open && self.records.row(&Path::new(&join(&join(dir, b".git"), &name)))?.agreed != Some(Some(here)) {
                names.push(name)
            }
        }
        if Checkout::read(bytes).is_some_and(|c| names.iter().all(|n| c.more.contains(n))) {
            return Ok(false);
        }
        self.records.set_meta(&more(dir), &postcard::to_stdvec(&names)?)?;
        self.repos.get_mut(dir).into_iter().for_each(|r| r.stale = true);
        Ok(true)
    }
    /// Files that git does not track would go. Perhaps the other laptop's list only hides them, and there is a question about the list.
    fn waits_for_list(&self, dir: &[u8], new: &Checkout) -> Result<bool> {
        let Some(repo) = self.repos.get(dir) else { return Ok(false) };
        if !self.records.row(&Path::new(crate::ignore::LIST))?.open() {
            return Ok(false);
        }
        let after: HashSet<&[u8]> = new.files.iter().map(|f| &f.path[..]).chain(new.index.iter().flatten().map(|e| &e.path[..])).collect();
        Ok(repo.files().any(|(p, _)| !after.contains(p) && !repo.tracks(p) && !self.rules_hide(&join(dir, p))))
    }
    /// This cannot be put in place as long as the checkouts are here that are here now. Nothing is written down for it, and it is
    /// offered again.
    pub(crate) fn refuse(&mut self, path: &Path, new: Option<&[u8]>) -> Result<bool> {
        let Some((dir, what)) = item(path.bytes()) else { return Ok(false) };
        let why = match (&what, new) {
            (Item::Checkout, Some(new)) => match Checkout::read(new) {
                Some(new) if self.waits_for_list(dir, &new)? => Some(WAITS.into()),
                Some(new) => new.branch().and_then(|b| self.elsewhere(new.of.as_deref().unwrap_or(dir), dir, b)),
                None => None,
            },
            (Item::Checkout, None) => match self.repos.get(dir).map(|r| (r.trees.first().map(|t| t.at.clone()), r.bytes.clone())) {
                Some((Some(at), bytes)) => {
                    // Once more as a question, if the other laptop does not know of it.
                    if self.has_more(dir, &bytes)? {
                        self.pending.insert(path.clone());
                    }
                    Some(format!("its worktree {at} is still here"))
                }
                _ => None,
            },
            (Item::Ref(name), _) => self.elsewhere(dir, dir, name),
            _ => None,
        };
        let refused = why.is_some();
        why.into_iter().for_each(|why| drop(self.refused.insert(path.clone(), why)));
        Ok(refused)
    }
    fn put_in(&mut self, path: &Path, slot: Slot) -> Result<Moved> {
        let Some(bytes) = self.beside(&slot.file("new"))? else { return Ok(Moved::No) };
        let (dir, what) = item(path.bytes()).unwrap();
        let done = match what {
            Item::Checkout => {
                let Some(new) = Checkout::read(&bytes) else { return Ok(Moved::Busy) };
                self.land(dir, slot, Some(&new))?
            }
            _ => self.land_one(path, dir, &what, slot, Some(&bytes))?,
        };
        if !done {
            return Ok(Moved::Busy);
        }
        self.step()?;
        self.side.remove(&slot.file("new"))?;
        let wanted = Hash(*blake3::hash(&bytes).as_bytes());
        // What a person changed since is an edit after this.
        Ok(Moved::Done(match self.virtual_file(path.bytes()) {
            Ok(now) => now.filter(|n| n.0.hash == wanted).and_then(|n| n.0.sig),
            Err(e) if e.one_file => None,
            Err(e) => return Err(e),
        }))
    }
    /// The empty folders that are left of a repository.
    fn clear(&mut self, dir: &[u8]) -> Result<()> {
        let git = join(dir, b".git");
        let link = self.links.remove(dir);
        let top = link.as_ref().map_or(git.clone(), |l| l.own());
        let dirs = std::cell::RefCell::new(vec![top.clone()]);
        dirs.borrow_mut().extend(link.map(|l| join(&l.main, b".git/worktrees")));
        let all = |d: &[u8]| {
            dirs.borrow_mut().push(d.to_vec());
            false
        };
        self.root.list_all(&top, all, |_| false)?;
        let mut dirs = dirs.into_inner();
        dirs.sort_by_key(|d| std::cmp::Reverse(d.len()));
        for d in dirs {
            self.root.remove_dir(&d)?
        }
        self.leave(&Path::new(&git))
    }
    /// Usually nothing had been changed yet.
    fn put_back(&mut self, path: &Path, slot: Slot) -> Result<Moved> {
        let (dir, what) = item(path.bytes()).unwrap();
        if let (Item::Ref(_), None, Some(bytes)) = (&what, self.fresh(path)?, self.beside(&slot.file("old"))?) {
            self.side.remove(&slot.file("old"))?;
            if !self.land_one(path, dir, &what, slot, Some(&bytes))? {
                return Ok(Moved::Busy);
            }
        }
        self.side.remove(&slot.file("old"))?;
        Ok(Moved::Done(None))
    }
    fn beside(&mut self, path: &[u8]) -> Result<Option<Vec<u8>>> {
        self.side.read(path)?.map(|f| f.read()).transpose()
    }
    fn there(&mut self, path: &[u8]) -> Result<Option<Vec<u8>>> {
        self.root.read(path)?.map(|f| f.read()).transpose()
    }

    /// All of these, or none and `false`. An end of the program must not leave one behind: `unlock_all`.
    fn lock(&mut self, locks: &[Vec<u8>]) -> Result<bool> {
        self.side.replace(b"repos/locks", &postcard::to_stdvec(locks)?)?;
        self.locked = true;
        // On the disk before one of them gets its name: a power cut could leave an empty lock, which nobody would know as
        // ours. `unlock` brings them back, so this is seldom needed.
        let ours: Vec<_> = (0..locks.len()).map(spare).collect();
        let mut written = false;
        for at in &ours {
            self.step()?;
            if self.side.stat(at)?.is_none() {
                self.side.write(at, MINE, Kind::File)?;
                written = true
            }
        }
        if written {
            if let Err(e) = self.side.flush() {
                self.no_spares()?;
                return Err(e);
            }
        }
        let start = Instant::now();
        for (n, to) in locks.iter().enumerate() {
            loop {
                self.step()?;
                if let Renamed::Yes(..) = self.side.rename(&ours[n], Some(&mut self.root), to)? {
                    break;
                }
                // One of ours that stayed there when the folder was away for a moment.
                if self.is_mine(to)? {
                    self.root.remove(to)?;
                    continue;
                }
                if start.elapsed() > PATIENCE {
                    self.unlock(&locks[..n])?;
                    return Ok(false);
                }
                thread::sleep(Duration::from_millis(5))
            }
        }
        Ok(true)
    }
    fn unlock(&mut self, locks: &[Vec<u8>]) -> Result<()> {
        self.locked = false;
        for (n, at) in locks.iter().enumerate() {
            self.step()?;
            if self.is_mine(at)? && !matches!(self.root.rename(at, Some(&mut self.side), &spare(n))?, Renamed::Yes(..)) {
                self.root.remove(at)?
            }
        }
        self.side.remove(b"repos/locks")
    }
    /// Those of an earlier run may not be on the disk.
    fn no_spares(&mut self) -> Result<()> {
        for path in self.side.list(b"repos", |_| false)?.iter().filter(|p| p.starts_with(b"repos/lock")) {
            self.side.remove(path)?
        }
        Ok(())
    }
    pub(crate) fn is_mine(&mut self, lock: &[u8]) -> Result<bool> {
        // Windows can keep the name and the length through a power cut, and not what is in it. Git writes no such thing.
        Ok(self.there(lock)?.is_some_and(|l| l == MINE || l == [0; MINE.len()]))
    }

    fn land(&mut self, dir: &[u8], slot: Slot, new: Option<&Checkout>) -> Result<bool> {
        let was = self.beside(&slot.file("old"))?;
        if was.is_none() && (self.repos.contains_key(dir) || self.apart.contains(dir)) {
            return Ok(false);
        }
        let old = was.as_deref().and_then(Checkout::read).unwrap_or_default();
        let before = self.links.get(dir).cloned();
        if let Some(new) = new {
            if !self.link(dir, new, was.is_some())? {
                return Ok(false);
            }
        }
        let r = self.land_linked(dir, slot, &old, was.as_deref(), new, before.as_ref());
        if !matches!(r, Ok(true)) && new.is_some() {
            match before {
                Some(link) => drop(self.links.insert(dir.into(), link)),
                None => drop(self.links.remove(dir)),
            }
        }
        r
    }
    /// Says what this checkout belongs to from now on. `false`: that is not here.
    fn link(&mut self, dir: &[u8], new: &Checkout, here: bool) -> Result<bool> {
        let link = self.links.get(dir).cloned();
        let Some(main) = &new.of else {
            if link.is_some() {
                self.refused.insert(Path::new(&join(dir, b".git")), "here it is a worktree, and on the other laptop a repository of its own".into());
            }
            return Ok(link.is_none());
        };
        if link.as_ref().is_some_and(|l| l.main == *main) {
            return Ok(true);
        }
        let known = |r: &Repo| r.trouble.is_none() && r.seen.is_some() && r.now.of.is_none();
        if here && link.is_none() || main == dir || !self.repos.get(main).is_some_and(known) {
            self.refused.insert(Path::new(&join(dir, b".git")), format!("it is a worktree of {}, which is not here", String::from_utf8_lossy(main)));
            return Ok(false);
        }
        let short: Vec<u8> = dir.rsplit(|&b| b == b'/').next().unwrap_or_default().iter().map(|&b| if b <= b' ' || b"~^:?*[\\".contains(&b) { b'-' } else { b }).collect();
        let short = short.strip_prefix(b".").map_or(short.clone(), |s| [b"-", s].concat());
        for n in 0.. {
            let link = Link { main: main.clone(), name: if n == 0 { short.clone() } else { [&short[..], format!("{n}").as_bytes()].concat() } };
            // Or what git still has of one that was here before.
            let was = match self.there(&join(&link.own(), b"gitdir"))? {
                Some(text) => self.inside(&link.own(), &text) == Some(join(dir, b".git")),
                None => false,
            };
            if was || !self.root.is_folder(&link.own())? {
                self.links.insert(dir.into(), link);
                break;
            }
        }
        Ok(true)
    }
    fn land_linked(&mut self, dir: &[u8], slot: Slot, old: &Checkout, was: Option<&[u8]>, new: Option<&Checkout>, before: Option<&Link>) -> Result<bool> {
        let mut locks = vec![b"index.lock".to_vec(), b"HEAD.lock".to_vec()];
        let branches = [old, new.unwrap_or(old)].map(|c| c.branch().map(|b| [b, b".lock"].concat()));
        locks.extend(branches.into_iter().flatten());
        if new.is_some_and(|n| n.branch().is_some() && n.tip.is_none()) {
            locks.push(b"packed-refs.lock".to_vec())
        }
        locks.dedup();
        let mut locks: Vec<_> = locks.iter().map(|n| self.git_path(dir, n)).collect();
        if !self.lock(&locks)? {
            return Ok(false);
        }
        let r = self.land_locked(dir, slot, old, was, new, before);
        let landed = matches!(r, Ok(true));
        if landed {
            wait_for_git(&self.path_of(dir))
        }
        // `index.lock` goes last.
        locks.reverse();
        let unlocked = self.unlock(&locks);
        if let (None, true) = (&new, landed) {
            self.clear(dir)?
        }
        let landed = r?;
        unlocked?;
        Ok(landed)
    }
    fn land_locked(&mut self, dir: &[u8], slot: Slot, old: &Checkout, was: Option<&[u8]>, new: Option<&Checkout>, before: Option<&Link>) -> Result<bool> {
        // Still as it was, now that git waits.
        if let Some(was) = was {
            self.repos.get_mut(dir).into_iter().for_each(|r| r.stale = true);
            let link = self.links.get(dir).cloned();
            self.look_into(dir)?;
            if self.repos.get(dir).is_none_or(|r| r.bytes != was || r.trouble.is_some()) {
                return Ok(false);
            }
            // The one that it gets, not the one that is there.
            link.into_iter().for_each(|link| drop(self.links.insert(dir.into(), link)))
        }
        let main = self.main_of(dir).to_vec();
        if main != dir {
            self.repos.get_mut(&main).into_iter().for_each(|r| r.stale = true);
            self.look_into(&main)?
        }
        // Or a branch was made just now.
        if new.is_none() && self.has_more(dir, was.unwrap_or_default())? {
            return Ok(false);
        }
        let why = match new {
            Some(new) => new.branch().and_then(|b| self.elsewhere(&main, dir, b)),
            None => self.repos.get(dir).and_then(|r| r.trees.first()).map(|t| format!("its worktree {} is still here", t.at)),
        };
        if let Some(why) = why {
            self.refused.insert(Path::new(&join(dir, b".git")), why);
            return Ok(false);
        }
        let Some((journal, sigs)) = self.plan(dir, slot, old, new, before)? else { return Ok(false) };
        if was.is_none() && self.splits.contains_key(dir) {
            self.set_split(dir, Some(Split::Back))?
        }
        self.side.write(&slot.file("journal"), &sealed(&journal)?, Kind::File)?;
        files::flush_hard(&mut self.side, self.options.pads)?;
        self.step()?;
        if !self.swap_all(slot, &journal, &sigs)? {
            self.side.remove(&slot.file("journal"))?;
            return Ok(false);
        }
        self.set_points(&journal)?;
        self.step()?;
        self.side.write(&slot.file("done"), b"", Kind::File)?;
        self.step()?;
        self.records.forget_meta(&more(dir))?;
        if main != dir {
            self.repos.get_mut(&main).into_iter().for_each(|r| r.stale = true);
            self.pending.insert(Path::new(&join(&main, b".git")));
        }
        if new.is_none() {
            self.repos.remove(dir);
            return Ok(true);
        }
        self.reflog(dir, old, new.unwrap())?;
        let new = new.unwrap();
        let left_alone = self.left_alone(dir, new)?;
        let gone: Vec<&Covered> = old.files.iter().filter(|f| self.rules_hide(&join(dir, &f.path)) && new.files.binary_search_by(|n| n.path.cmp(&f.path)).is_err()).collect();
        let repo = self.repos.entry(dir.to_vec()).or_insert_with(Repo::new);
        repo.stale = true;
        // Of these only the description is new.
        left_alone.iter().for_each(|f| repo.adopt(f));
        for f in gone {
            repo.drop_hidden(&f.path);
        }
        journal.swaps.iter().for_each(|s| repo.touch(Some(rest(dir, &s.path))));
        self.look_into(dir).or_else(|e| if e.one_file { Ok(()) } else { Err(e) })?;
        Ok(true)
    }
    /// What has to be done. `None`: something is missing or in the way.
    #[allow(clippy::type_complexity)]
    fn plan(&mut self, dir: &[u8], slot: Slot, old: &Checkout, new: Option<&Checkout>, before: Option<&Link>) -> Result<Option<(Journal, Vec<Option<Sig>>)>> {
        let git = join(dir, b".git");
        let link = self.links.get(dir).cloned();
        let (mut swaps, mut sigs) = (vec![], vec![]);
        let known: HashMap<&[u8], &Covered> = old.files.iter().map(|f| (&f.path[..], f)).collect();
        let sig = |place: &Place, path: &[u8]| place.repos.get(dir).and_then(|r| r.file(path)).map(|f| f.0);
        let Some(new) = new else {
            // `HEAD` first, or the file that says where it is: without it this is no repository any more.
            let own = link.as_ref().map_or(git.clone(), |l| l.own());
            let mut all = self.root.list_all(&own, |_| false, |_| false)?;
            all.retain(|p| !p.ends_with(b".lock"));
            // A branch or a worktree that was made since the last look.
            let made = |p: &Vec<u8>, repo: &Repo| {
                let name = &p[own.len() + 1..];
                (ref_item(name) || name.starts_with(b"worktrees/") && name.ends_with(b"/gitdir")) && repo.raw.get(name).is_none()
            };
            if link.is_none() && self.repos.get(dir).is_some_and(|r| all.iter().any(|p| made(p, r))) {
                self.repos.get_mut(dir).into_iter().for_each(|r| r.stale = true);
                return Ok(None);
            }
            all.sort_by_key(|p| p[own.len()..] != b"/HEAD"[..]);
            if link.is_some() {
                all.insert(0, git);
                if let (None, Some(id)) = (old.branch(), old.commit()) {
                    self.save_tip(dir, b"refs/heads/HEAD", &id)? // no branch has it
                }
            }
            for path in all {
                sigs.push(self.root.stat(&path)?);
                swaps.push(Swap { path, old: None, new: None })
            }
            let tracked: HashSet<&[u8]> = old.index.iter().flatten().map(|e| &e.path[..]).collect();
            for f in &old.files {
                // What the person's list hides stays, as in any other folder that is deleted.
                if !tracked.contains(&f.path[..]) && self.rules_hide(&join(dir, &f.path)) {
                    continue;
                }
                sigs.push(sig(self, &f.path));
                swaps.push(Swap { path: join(dir, &f.path), old: Some(f.hash), new: None })
            }
            return Ok(Some((Journal { dir: dir.into(), swaps, points: vec![], gone: true, link }, sigs)));
        };
        // It belongs to another main folder now, which may be the old one with another name.
        let moved = before.is_some() && before != link.as_ref();
        let fresh = link.is_some() && (moved || before.is_none());
        for own in before.filter(|_| moved).into_iter().chain(link.as_ref().filter(|_| fresh)).map(|l| l.own()) {
            for path in self.root.list_all(&own, |_| false, |_| false)?.into_iter().filter(|p| !p.ends_with(b".lock")) {
                sigs.push(self.root.stat(&path)?);
                swaps.push(Swap { path, old: None, new: None })
            }
        }
        // Files that belonged to the old one and are not in the new one go, except for those that are only ignored now.
        let exclude = self.there(&self.git_path(dir, b"info/exclude"))?.unwrap_or_default();
        let mut ignored = Ignored::new(&exclude, false);
        for f in new.files.iter().filter(|f| f.path.rsplit(|&b| b == b'/').next() == Some(b".gitignore")) {
            let same = known.get(&f.path[..]).is_some_and(|b| b.hash == f.hash);
            let full = join(dir, &f.path);
            let text = if same { self.there(&full)? } else { None };
            let Some(text) = text.map_or_else(|| self.beside(&staged(&full, &f.hash)), |t| Ok(Some(t)))?.map_or_else(|| self.there(&full), |t| Ok(Some(t)))? else { return Ok(None) };
            ignored.add(f.path[..f.path.len() - 10].strip_suffix(b"/").unwrap_or_default(), &text)
        }
        let list = Path::new(crate::ignore::LIST);
        use syncia_core::Disk as _;
        let settled = !self.records.row(&list)?.open() && self.pack(slot.0).is_none_or(|p| p.items.iter().all(|i| i.path != list));
        let tracked: HashSet<&[u8]> = new.index.iter().flatten().map(|e| &e.path[..]).collect();
        let was_tracked: HashSet<&[u8]> = old.index.iter().flatten().map(|e| &e.path[..]).collect();
        let after: HashSet<&[u8]> = new.files.iter().map(|f| &f.path[..]).collect();
        for f in old.files.iter().filter(|f| !after.contains(&f.path[..])) {
            let full = join(dir, &f.path);
            let tracked = tracked.contains(&f.path[..]) || was_tracked.contains(&f.path[..]);
            if !was_tracked.contains(&f.path[..]) && self.rules_hide(&full) {
                continue; // it stays as it is on both
            }
            if tracked || !ignored.file(&f.path) {
                // Perhaps the other laptop's list hides it only now, and that list is not here yet.
                if !tracked && !settled {
                    self.refused.insert(Path::new(&git), WAITS.into());
                    return Ok(None);
                }
                sigs.push(sig(self, &f.path));
                swaps.push(Swap { path: join(dir, &f.path), old: Some(f.hash), new: None })
            }
        }
        let left_alone: HashSet<Vec<u8>> = self.left_alone(dir, new)?.into_iter().map(|f| f.path).collect();
        for f in new.files.iter().filter(|f| !left_alone.contains(&f.path)) {
            let full = join(dir, &f.path);
            let was = match known.get(&f.path[..]) {
                Some(b) if b.hash == f.hash => continue,
                // What was hidden so far may be another one by now, or gone.
                Some(_) if self.rules_hide(&full) && !was_tracked.contains(&f.path[..]) => match self.steady(&At::Live(Path::new(&full)))? {
                    None => None,
                    Some((sig, body, _)) => {
                        let here = syncia_core::Body::hash(&body);
                        if here_is(here, f) {
                            continue;
                        }
                        Some((here, sig))
                    }
                },
                Some(b) => Some((b.hash, sig(self, &f.path))),
                None => match self.steady(&At::Live(Path::new(&full)))? {
                    None => None,
                    Some((sig, body, _)) => {
                        use syncia_core::Body;
                        let (here, row) = (body.hash(), self.records.row(&Path::new(&full))?);
                        if here_is(here, f) {
                            continue;
                        }
                        // One that nobody but this laptop knows yet is not put aside.
                        if row.seen.map(|s| s.hash) != Some(here) || row.agreed != Some(Some(here)) {
                            self.refused.insert(Path::new(&join(dir, b".git")), format!("{} is here too, and is another file", String::from_utf8_lossy(&f.path)));
                            return Ok(None);
                        }
                        Some((here, sig))
                    }
                },
            };
            if self.side.stat(&staged(&full, &f.hash))?.is_none() {
                return Ok(None);
            }
            sigs.push(was.and_then(|w| w.1));
            swaps.push(Swap { path: full, old: was.map(|w| w.0), new: Some((f.kind, f.hash)) })
        }
        let changed: HashSet<&[u8]> = swaps.iter().map(|s| rest(dir, &s.path)).collect();

        let objects = self.objects(dir)?;
        for id in new.objects() {
            if !objects.has(&mut self.root, &id)? {
                return Ok(None);
            }
        }
        let mut raw = self.repos.get(dir).filter(|_| !moved).map(|r| r.raw.clone()).unwrap_or_default();
        let refs = self.refs_of(dir);
        if link.is_some() {
            // Its branch may not have been open here, and `W/.git` is written like the others.
            let main = self.repos.get(self.main_of(dir)).map(|r| r.raw.files.clone()).unwrap_or_default();
            raw.files.extend(main.into_iter().filter(|f| f.0.starts_with(b"refs/") && !going_on(&f.0) || f.0 == b"packed-refs"));
            for name in [&b"gitdir"[..], b"commondir"].into_iter().filter(|_| !fresh) {
                if let Some(text) = self.there(&self.git_path(dir, name))? {
                    raw.files.insert(name.into(), text);
                }
            }
        }
        // No commit is lost.
        let lost = match (new.branch(), new.tip) {
            (Some(branch), tip) => refs.get(branch).filter(|o| Some(**o) != tip).map(|o| (branch.to_vec(), *o)),
            _ => None,
        };
        let head = if old.branch().is_none() { old.commit().map(|o| (b"refs/heads/HEAD".to_vec(), o)) } else { None };
        for (name, id) in lost.into_iter().chain(head) {
            let safe = match new.commit() {
                Some(tip) => objects.contains(&mut self.root, &tip, &id)?,
                None => false,
            };
            if safe {
                continue;
            }
            // There is a question about this branch, or the other laptop never had these commits: that must stay in sight.
            let row = self.records.row(&Path::new(&self.git_path(dir, &name)))?;
            if row.open() && name.starts_with(b"refs/heads/") && old.branch() != Some(&name) {
                self.keep_branch(dir, &refs, &name, &id)?
            } else {
                self.save_tip(dir, &name, &id)?
            }
        }
        let mut points = vec![];
        let mut point = |name: &[u8], new: Option<Vec<u8>>| {
            let old = raw.get(name).map(|b| b.to_vec());
            if old != new {
                points.push((name.to_vec(), old, new))
            }
        };
        if raw.get(b"HEAD").is_none() && link.is_none() {
            let more = if WINDOWS { "\tsymlinks = false\n\tignorecase = true\n" } else { "" };
            let config = format!("[core]\n\trepositoryformatversion = 0\n\tfilemode = {}\n\tbare = false\n\tlogallrefupdates = true\n{more}", !WINDOWS);
            if self.there(&join(&git, b"config"))?.is_none() {
                point(b"config", Some(config.into_bytes()))
            }
        }
        if let Some(branch) = new.branch().filter(|b| refs.get(*b).copied() != new.tip) {
            if let (None, Some(text)) = (new.tip, raw.get(b"packed-refs")) {
                point(b"packed-refs", Some(without_packed(text, branch)))
            }
            point(branch, new.tip.map(|tip| format!("{tip}\n").into_bytes()))
        }
        if link.is_some() && raw.get(b"gitdir").is_none() {
            point(b"commondir", Some(b"../..\n".to_vec()));
            point(b"gitdir", Some([&self.absolute(&git)[..], b"\n"].concat()))
        }
        if raw.get(b"HEAD").map(|h| h.trim_ascii()) != Some(&new.head) {
            point(b"HEAD", Some([&new.head[..], b"\n"].concat()))
        }
        for name in old.going_on.keys().filter(|n| !new.going_on.contains_key(*n)) {
            point(name, None)
        }
        for (name, text) in &new.going_on {
            point(name, Some(text.clone()))
        }
        let stats = self.repos.get(dir).map(|r| r.stats()).unwrap_or_default();
        if old.index != new.index || raw.get(b"index").is_none() {
            let index = new.index.as_ref().map(|all| {
                let entry = |e: &Entry| {
                    let known = stats.get(&(e.path.clone(), e.stage)).filter(|s| s.0 == *e && !changed.contains(&e.path[..]));
                    (e.clone(), known.map_or([0; 9], |s| s.1))
                };
                write_index(&all.iter().map(entry).collect::<Vec<_>>())
            });
            point(b"index", index)
        }
        let mut points: Vec<Point> = points.into_iter().map(|(name, old, new)| Point { path: self.git_path(dir, &name), old, new }).collect();
        if let Some(link) = &link {
            let (old, new) = (self.there(&git)?, [b"gitdir: ", &self.absolute(&link.own())[..], b"\n"].concat());
            if raw.get(b"gitdir").is_none() {
                points.push(Point { path: git, old, new: Some(new) }) // last, and only now git finds it
            }
        }
        Ok(Some((Journal { dir: dir.into(), swaps, points, gone: false, link }, sigs)))
    }
    /// Every file, each with a last look. If one is in the way, all go back.
    fn swap_all(&mut self, slot: Slot, journal: &Journal, sigs: &[Option<Sig>]) -> Result<bool> {
        let mut done = vec![];
        // A file may take the name of a folder.
        let (going, coming): (Vec<usize>, Vec<usize>) = (0..sigs.len()).partition(|&k| journal.swaps[k].new.is_none());
        for k in going.iter().chain(&coming).copied() {
            self.step()?;
            let s = &journal.swaps[k];
            if Some(&k) == coming.first() {
                for &k in &going {
                    self.leave(&Path::new(&journal.swaps[k].path))?
                }
            }
            let mut fine = true;
            if s.old.is_some() || s.new.is_none() {
                fine = false;
                if let Renamed::Yes(before, _) = self.rename_out(&s.path, &slot.out(k))? {
                    done.push((k, true));
                    let open = self.side.read(&slot.out(k))?.map(|f| Ok::<_, Error>(matches!(f.lease()?, Lease::Refused))).transpose()?;
                    fine = Some(before) == sigs[k] && open == Some(false)
                } else if journal.gone && self.root.stat(&s.path)?.is_none() {
                    // A person deletes the same one here just now. Half of it must not come back.
                    fine = true
                }
            }
            // A branch or a worktree that git was just making. Without `HEAD` it begins with no other one.
            if fine && journal.gone && journal.link.is_none() && Some(&k) == going.last() {
                let git = join(&journal.dir, b".git");
                let mut left = self.root.list_all(&git, |_| false, |_| false)?.into_iter().map(|p| p[git.len() + 1..].to_vec());
                if left.any(|n| !n.ends_with(b".lock") && (ref_item(&n) || n.starts_with(b"worktrees/"))) {
                    self.repos.get_mut(&journal.dir).into_iter().for_each(|r| r.stale = true);
                    fine = false
                }
            }
            if let (true, Some((kind, hash))) = (fine, &s.new) {
                self.step()?;
                fine = self.place_file(&s.path, *kind, hash, &slot.out(k))?;
                if fine {
                    done.push((k, false))
                }
            }
            if !fine {
                for (k, old) in done.into_iter().rev() {
                    let s = &journal.swaps[k];
                    let r = match (old, &s.new) {
                        (true, _) => {
                            self.take_back(&slot.out(k), &s.path)?;
                            continue;
                        }
                        (false, Some((_, hash))) => {
                            let r = self.root.rename(&s.path, Some(&mut self.side), &staged(&s.path, hash));
                            // What went before it may be a file with the name of its folder.
                            self.leave(&Path::new(&s.path))?;
                            r
                        }
                        _ => continue,
                    };
                    r.map(drop).or_else(|e| if e.one_file { Ok(()) } else { Err(e) })?
                }
                return Ok(false);
            }
        }
        if coming.is_empty() {
            for &k in &going {
                self.leave(&Path::new(&journal.swaps[k].path))?
            }
        }
        Ok(true)
    }
    /// If a person saved another file there meanwhile, this one is an old version.
    fn take_back(&mut self, from: &[u8], path: &[u8]) -> Result<()> {
        let start = Instant::now();
        loop {
            match self.side.rename(from, Some(&mut self.root), path) {
                Ok(Renamed::Yes(..)) => return Ok(()),
                Err(e) if !e.one_file => return Err(e),
                Ok(Renamed::No) => return self.to_history(from, path),
                _ if start.elapsed() >= LAST_WAIT => return self.to_history(from, path),
                _ => thread::sleep(Duration::from_millis(5)),
            }
        }
    }
    fn rename_out(&mut self, path: &[u8], to: &[u8]) -> Result<Renamed> {
        self.root.rename(path, Some(&mut self.side), to).or_else(|e| if e.one_file { Ok(Renamed::Busy) } else { Err(e) })
    }
    fn place_file(&mut self, path: &[u8], kind: Kind, hash: &Hash, old: &[u8]) -> Result<bool> {
        let from = staged(path, hash);
        if let Some(mode) = self.side.mode(old)? {
            self.side.set_kind(&from, kind, Some(mode))?
        }
        match self.side.rename(&from, Some(&mut self.root), path) {
            Ok(Renamed::Yes(..)) => Ok(true),
            Err(e) if !e.one_file => Err(e),
            _ => Ok(false),
        }
    }
    fn set_points(&mut self, journal: &Journal) -> Result<()> {
        let git = join(&journal.dir, b".git");
        if !journal.gone && journal.link.is_none() {
            // Git wants these folders, also if nothing is in them.
            for name in [&b"objects/info"[..], b"refs/heads"] {
                if !self.root.is_folder(&join(&git, name))? {
                    let file = join(&git, &[name, b"/syncia"].concat());
                    self.root.write(&file, b"", Kind::File)?;
                    self.root.remove(&file)?
                }
            }
        }
        for p in &journal.points {
            self.step()?;
            self.set_point(&p.path, p.new.as_deref())?
        }
        // To git, such a folder alone is a rebase that goes on. It stays if something is in it.
        let ended: std::collections::BTreeSet<&[u8]> = journal.points.iter().filter(|p| p.new.is_none()).filter_map(|p| Some(&p.path[..p.path.iter().rposition(|&b| b == b'/')?])).collect();
        for dir in ended.into_iter().filter(|d| [&b"/rebase-merge"[..], b"/rebase-apply", b"/sequencer"].iter().any(|n| d.ends_with(n))) {
            self.root.remove_dir(dir)?
        }
        Ok(())
    }
    fn set_point(&mut self, at: &[u8], new: Option<&[u8]>) -> Result<()> {
        let start = Instant::now();
        loop {
            let r = match new {
                Some(new) => self.root.replace(at, new),
                None => self.root.remove(at),
            };
            match r {
                // On Windows somebody may be reading it.
                Err(e) if e.one_file && start.elapsed() < LAST_WAIT => thread::sleep(Duration::from_millis(5)),
                r => return r,
            }
        }
    }
    /// A commit that no branch would have any more, for as long as the old versions of today are kept.
    fn save_tip(&mut self, dir: &[u8], name: &[u8], id: &Oid) -> Result<()> {
        let short = name.strip_prefix(b"refs/heads/").or(name.strip_prefix(b"refs/")).unwrap_or(name);
        let text = format!("{id}\n").into_bytes();
        // `git gc` may have moved the ones of before.
        let git = join(self.main_of(dir), b".git");
        let packed = packed(&self.there(&join(&git, b"packed-refs"))?.unwrap_or_default());
        let day = format!("refs/syncia/{}/", date());
        let mut names: Vec<Vec<u8>> = self.root.list_all(&join(&git, day[..day.len() - 1].as_bytes()), |_| false, |_| false)?.iter().map(|p| rest(&git, p).to_vec()).collect();
        names.extend(packed.keys().cloned());
        // `a` and `a/b` cannot both be there, nor `a` and `A` on Windows.
        let blocks = |a: &[u8], b: &[u8]| { let (a, b) = (a.to_ascii_lowercase(), b.to_ascii_lowercase()); a != b && (below(&a, &b) || below(&b, &a)) };
        for n in 1.. {
            let name = [day.as_bytes(), if n == 1 { String::new() } else { format!("{n}/") }.as_bytes(), short].concat();
            if names.iter().any(|there| blocks(there, &name) || *there != name && there.eq_ignore_ascii_case(&name)) {
                continue;
            }
            let at = join(&git, &name);
            let there = packed.get(&name).map(|id| format!("{id}\n").into_bytes());
            match self.there(&at)?.or(there) {
                Some(there) if there == text => return Ok(()),
                Some(_) => {}
                None => {
                    self.show(&at, &text)?;
                    // Only then may the branch go on.
                    return files::flush(&mut self.root, &mut self.side);
                }
            }
        }
        Ok(())
    }
    /// The branch goes on without this commit, so it gets one of its own beside it.
    fn keep_branch(&mut self, dir: &[u8], refs: &std::collections::BTreeMap<Vec<u8>, Oid>, name: &[u8], id: &Oid) -> Result<()> {
        for n in 1.. {
            let name = [name, b"-syncia", if n == 1 { String::new() } else { format!("-{n}") }.as_bytes()].concat();
            match refs.get(&name) {
                Some(there) if there == id => break,
                Some(_) => {}
                None => {
                    self.show(&self.git_path(dir, &name), format!("{id}\n").as_bytes())?;
                    return files::flush(&mut self.root, &mut self.side);
                }
            }
        }
        Ok(())
    }
    /// A name of ours for a commit. After a power cut it is there with this content or not at all, or git would not work any more.
    pub(super) fn show(&mut self, at: &[u8], text: &[u8]) -> Result<()> {
        let part = b"repos/name";
        self.side.write(part, text, Kind::File)?;
        files::flush(&mut self.root, &mut self.side)?;
        self.root.remove(at)?;
        match self.side.rename(part, Some(&mut self.root), at)? {
            Renamed::Yes(..) => Ok(()),
            _ => Err(Error { what: "somebody else uses the name of a branch".into(), one_file: true, elsewhere: false }),
        }
    }
    /// `false`: git is at work.
    pub(super) fn unshow(&mut self, dir: &[u8], name: &[u8]) -> Result<bool> {
        let git = join(self.main_of(dir), b".git");
        let (at, locks) = (join(&git, b"packed-refs"), [join(&git, b"packed-refs.lock")]);
        let has = |text: Option<Vec<u8>>| text.filter(|t| packed(t).contains_key(name));
        if has(self.there(&at)?).is_some() {
            if !self.lock(&locks)? {
                return Ok(false);
            }
            let r = match has(self.there(&at)?) {
                Some(text) => self.set_point(&at, Some(&without_packed(&text, name))),
                None => Ok(()),
            };
            self.unlock(&locks)?;
            r?
        }
        self.root.remove(&join(&git, name))?;
        Ok(true)
    }
    /// The old versions of this day go, and with them the commits that no branch had any more. `false`: git is at work.
    pub(crate) fn drop_tips(&mut self, day: &str) -> Result<bool> {
        if self.options.read_only {
            return Ok(true);
        }
        let mut all = true;
        for dir in self.repos.keys().filter(|d| !self.links.contains_key(*d)).cloned().collect::<Vec<_>>() {
            let (git, top) = (join(&dir, b".git"), format!("refs/syncia/{day}"));
            let mut names: std::collections::BTreeSet<Vec<u8>> = self.root.list_all(&join(&git, top.as_bytes()), |_| false, |_| false)?.iter().map(|p| rest(&git, p).to_vec()).collect();
            names.extend(packed(&self.there(&join(&git, b"packed-refs"))?.unwrap_or_default()).into_keys().filter(|n| n.starts_with(format!("{top}/").as_bytes())));
            for name in names {
                all &= match self.unshow(&dir, &name) {
                    Err(e) if e.one_file => false,
                    gone => gone?,
                };
                self.leave_refs(&git, &name)?
            }
        }
        Ok(all)
    }
    /// So that `git reflog` says what happened.
    fn reflog(&mut self, dir: &[u8], old: &Checkout, new: &Checkout) -> Result<()> {
        let (Some(to), from) = (new.commit(), old.commit()) else { return Ok(()) };
        if from == Some(to) && old.head == new.head {
            return Ok(());
        }
        let secs = os::time::SystemTime::now().duration_since(os::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let line = format!("{} {to} Syncia <syncia> {secs} +0000\tsyncia: from the other laptop\n", from.unwrap_or(Oid([0; 20])));
        let logs = [Some(&b"HEAD"[..]), new.branch().filter(|_| old.branch() == new.branch())];
        for name in logs.into_iter().flatten() {
            let at = self.git_path(dir, &join(b"logs", name));
            let before = self.there(&at)?.unwrap_or_default();
            self.set_point(&at, Some(&[&before[..], line.as_bytes()].concat()))?
        }
        Ok(())
    }

    /// A branch, a tag, a note, the stash or the settings.
    fn land_one(&mut self, path: &Path, dir: &[u8], what: &Item, slot: Slot, new: Option<&[u8]>) -> Result<bool> {
        if !self.repos.get(dir).is_some_and(|r| r.trouble.is_none() && r.seen.is_some()) || self.covered(path.bytes()) {
            return Ok(false);
        }
        let name = match what {
            Item::Ref(name) => name.clone(),
            _ => b"config".to_vec(),
        };
        let mut locks = vec![[&name[..], b".lock"].concat()];
        if name != b"config" {
            locks.push(b"packed-refs.lock".to_vec())
        }
        let locks: Vec<_> = locks.iter().map(|n| self.git_path(dir, n)).collect();
        if !self.lock(&locks)? {
            return Ok(false);
        }
        let r = self.land_one_locked(path, dir, &name, slot, new);
        self.unlock(&locks)?;
        self.repos.get_mut(dir).into_iter().for_each(|r| r.stale = true);
        r
    }
    fn land_one_locked(&mut self, path: &Path, dir: &[u8], name: &[u8], slot: Slot, new: Option<&[u8]>) -> Result<bool> {
        let was = self.beside(&slot.file("old"))?;
        self.repos.get_mut(dir).into_iter().for_each(|r| r.stale = true);
        let now = self.virtual_file(path.bytes())?.and_then(|_| self.content(path.bytes()));
        // An earlier try may have ended between the two steps below.
        if now != was && now.is_some() {
            return Ok(false);
        }
        let git = join(dir, b".git");
        let at = join(&git, name);
        self.step()?;
        if name == b"config" {
            let text = self.there(&at)?.unwrap_or_default();
            self.set_point(&at, Some(&with_shared(&text, new.unwrap_or_default())))?;
            return Ok(true);
        }
        let stash = name == b"refs/stash";
        let entries = |text: &[u8]| -> Vec<Oid> { text.split(|&b| b == b'\n').filter_map(|l| Oid::parse(if stash { l.get(41..81)? } else { l })).collect() };
        let (before, after) = (entries(was.as_deref().unwrap_or_default()), entries(new.unwrap_or_default()));
        let objects = self.objects(dir)?;
        if new.is_some() && after.is_empty() {
            return Ok(false);
        }
        // Open since a moment ago: it goes with the checkout.
        if self.covered(path.bytes()) {
            return Ok(false);
        }
        if let Some(why) = self.elsewhere(dir, dir, name) {
            self.refused.insert(path.clone(), why);
            return Ok(false);
        }
        for id in &after {
            if !objects.has(&mut self.root, id)? {
                return Ok(false);
            }
        }
        for id in before.iter().filter(|id| !after.contains(id)) {
            let safe = match after.last() {
                Some(tip) if !stash => objects.contains(&mut self.root, tip, id)?,
                _ => false,
            };
            if !safe {
                self.save_tip(dir, name, id)?
            }
        }
        // First out and then in, so that no other file ever looks like a branch. After a crash in between the core puts it in.
        self.step()?;
        self.root.remove(&at)?;
        self.step()?;
        let log = join(&git, b"logs/refs/stash");
        match after.last() {
            Some(id) => {
                let part = slot.file("ref");
                self.side.write(&part, format!("{id}\n").as_bytes(), Kind::File)?;
                if !matches!(self.side.rename(&part, Some(&mut self.root), &at)?, Renamed::Yes(..)) {
                    return Ok(false);
                }
                if stash {
                    self.step()?;
                    self.set_point(&log, new)?
                }
            }
            None => {
                // A command that saw this branch just before may be about to open it.
                wait_for_git(&self.path_of(dir));
                if let (Some(head), Some(old)) = (self.there(&join(&git, b"HEAD"))?, before.last()) {
                    if head.trim_ascii() == [b"ref: ", name].concat() {
                        self.set_point(&at, Some(format!("{old}\n").as_bytes()))?;
                        return Ok(false);
                    }
                }
                let packed = join(&git, b"packed-refs");
                if let Some(text) = self.there(&packed)? {
                    let left = without_packed(&text, name);
                    if left != text {
                        self.set_point(&packed, Some(&left))?
                    }
                }
                self.leave_refs(&git, name)?;
                if stash {
                    self.set_point(&log, None)?
                }
            }
        }
        Ok(true)
    }
    /// The empty folders of a branch `a/b`, or no branch could be called `a`.
    fn leave_refs(&mut self, git: &[u8], name: &[u8]) -> Result<()> {
        let mut at = name;
        while let Some(i) = at.iter().rposition(|&b| b == b'/').filter(|&i| i > 10) {
            at = &at[..i];
            self.root.remove_dir(&join(git, at))?
        }
        Ok(())
    }

    /// After a start and before anything else: every landing that was interrupted is finished, or had not begun.
    pub(crate) fn finish_landings(&mut self) -> Result<()> {
        if self.options.read_only {
            return Ok(());
        }
        if let Some(locks) = self.beside(b"repos/locks")?.and_then(|b| postcard::from_bytes::<Vec<Vec<u8>>>(&b).ok()) {
            self.unlock(&locks)?
        }
        self.no_spares()?;
        let mut old = vec![];
        for path in self.side.list(b"work", |_| false)? {
            let Some((slot, end)) = slot_of(&path) else { continue };
            match end {
                "journal" => match self.beside(&path)?.as_deref().and_then(opened) {
                    Some(journal) => {
                        if let Some(link) = &journal.link {
                            self.links.insert(journal.dir.clone(), link.clone());
                        }
                        if self.crashed || self.side.stat(&slot.file("done"))?.is_none() {
                            self.redo(slot, &journal)?
                        } else {
                            // The run that did it may have ended before all this was on the disk, and the journal goes soon.
                            journal.swaps.iter().map(|s| &s.path).chain(journal.points.iter().map(|p| &p.path)).for_each(|p| self.root.also(p));
                            if journal.gone && self.begun(&journal)? {
                                self.clear(&journal.dir)?
                            }
                        }
                    }
                    None => self.side.remove(&path)?, // the power went before it was whole, so nothing had begun
                },
                "old" => old.push(slot),
                _ => {}
            }
        }
        for slot in old {
            use syncia_core::Disk;
            let mut paths = self.ready_paths(slot.0).unwrap_or_default();
            if paths.is_empty() {
                paths = self.pack(slot.0).map_or(vec![], |p| p.items.into_iter().map(|i| i.path).collect())
            }
            let Some(path) = paths.get(slot.1 as usize).filter(|p| self.is_virtual(p)) else { continue };
            let untouched = match item(path.bytes()).unwrap().1 {
                Item::Checkout => self.side.stat(&slot.file("journal"))?.is_none(),
                _ => {
                    let was = self.beside(&slot.file("old"))?;
                    let now = self.virtual_file(path.bytes()).unwrap_or_default();
                    now.is_some() && self.content(path.bytes()) == was
                }
            };
            if untouched {
                self.side.remove(&slot.file("old"))?
            }
        }
        Ok(())
    }
    /// It is no repository any more.
    fn begun(&mut self, journal: &Journal) -> Result<bool> {
        let first = journal.swaps.first().map(|s| s.path.clone()).unwrap_or_default();
        Ok(self.root.stat(&first)?.is_none())
    }
    fn redo(&mut self, slot: Slot, journal: &Journal) -> Result<()> {
        let begun = !journal.gone || self.begun(journal)?;
        let locks = [&b"index.lock"[..], b"HEAD.lock"].map(|n| self.git_path(&journal.dir, n));
        // After a power cut a lock of git's own is one that nobody holds any more.
        let locked = self.lock(&locks)?;
        if !locked && !self.crashed {
            return Err(Error::new(format!("git is at work in {}, where something is not finished", String::from_utf8_lossy(&journal.dir))));
        }
        for (k, s) in journal.swaps.iter().enumerate().filter(|_| begun) {
            self.root.also(&s.path);
            let here = self.hash_of(&s.path, s.new.map(|n| n.0))?;
            let is_old = here.is_some_and(|h| s.old.is_none_or(|o| h.contains(&o)));
            let ready = match &s.new {
                Some((_, hash)) => self.side.stat(&staged(&s.path, hash))?.is_some() && !here.is_some_and(|h| h.contains(hash)),
                None => true,
            };
            if !ready || here.is_some() && !(is_old && (s.old.is_some() || journal.gone)) {
                continue;
            }
            if here.is_some() && !matches!(self.rename_out(&s.path, &slot.out(k))?, Renamed::Yes(..)) {
                continue;
            }
            if let Some((kind, hash)) = &s.new {
                self.place_file(&s.path, *kind, hash, &slot.out(k))?;
            } else {
                self.leave(&Path::new(&s.path))?
            }
        }
        // Unless git has been at work since.
        let mut ours = true;
        for p in &journal.points {
            let now = self.there(&p.path)?;
            let torn = self.crashed && now.as_ref().is_some_and(|n| n.iter().all(|&b| b == 0));
            ours &= torn || now == p.old || now == p.new
        }
        if ours {
            self.set_points(journal)?
        }
        for p in &journal.points {
            self.root.also(&p.path);
            self.root.remove(&[&p.path[..], b"..new"].concat())?
        }
        self.side.write(&slot.file("done"), b"", Kind::File)?;
        self.unlock(&locks)?;
        if journal.gone && begun {
            self.clear(&journal.dir)?
        }
        if journal.gone && !begun {
            for end in ["journal", "done"] {
                self.side.remove(&slot.file(end))?
            }
        }
        Ok(())
    }
    /// As this system says it, and as `kind` it would be.
    fn hash_of(&mut self, path: &[u8], kind: Option<Kind>) -> Result<Option<[Hash; 2]>> {
        use syncia_core::Body;
        let large = self.options.large;
        let body = match self.root.read(path).and_then(|f| f.map(|f| f.body(large, || true)).transpose()) {
            Err(e) if e.one_file => return Ok(Some([Hash([0; 32]); 2])),
            r => r?.flatten(),
        };
        Ok(body.map(|b| [b.hash(), if WINDOWS { kind.unwrap_or(Kind::File).version(blake3::Hash::from(b.hash().0)) } else { b.hash() }]))
    }

    /// The files that a landing replaced go to history, each under its own name.
    pub(crate) fn keep_replaced(&mut self, no: u64, i: u32) -> Result<()> {
        let slot = Slot(no, i);
        let Some(journal) = self.beside(&slot.file("journal"))?.as_deref().and_then(opened) else { return Ok(()) };
        for (k, s) in journal.swaps.iter().enumerate() {
            self.step()?;
            if self.side.stat(&slot.out(k))?.is_some() {
                self.to_history(&slot.out(k), &s.path)?
            }
        }
        self.side.remove_dir(&slot.file("d"))?;
        for end in ["journal", "done"] {
            self.step()?;
            self.side.remove(&slot.file(end))?
        }
        Ok(())
    }
    fn to_history(&mut self, from: &[u8], path: &[u8]) -> Result<()> {
        let mut to = [b"history/", date().as_bytes(), b"/", path].concat();
        for i in to.len() - path.len()..to.len() {
            if to[i] == b'/' && self.side.stat(&to[..i])?.is_some() {
                to[i] = b'~'
            }
        }
        for again in 1..10_000 {
            let to = if again == 1 { to.clone() } else { [&to[..], format!("~{again}").as_bytes()].concat() };
            match self.side.rename(from, None, &to) {
                Ok(Renamed::No) => {}
                Err(e) if !e.one_file => return Err(e),
                _ => break,
            }
        }
        Ok(())
    }
    /// The landings of all batches up to this one are safe on disk.
    pub(crate) fn drop_journals(&mut self, no: u64) -> Result<()> {
        for path in self.side.list(b"work", |_| false)? {
            if let Some((slot, "journal")) = slot_of(&path) {
                // With an old version in its slot it goes together with that.
                if slot.0 <= no && self.side.stat(&slot.file("old"))?.is_none() {
                    self.keep_replaced(slot.0, slot.1)?;
                    self.side.remove_dir(format!("work/{}", slot.0).as_bytes())?
                }
            }
        }
        Ok(())
    }
}
fn slot_of(path: &[u8]) -> Option<(Slot, &str)> {
    let (no, name) = std::str::from_utf8(path).ok()?.strip_prefix("work/")?.split_once('/')?;
    let (i, end) = name.split_once('.')?;
    Some((Slot(no.parse().ok()?, i.parse().ok()?), end))
}
fn rest<'a>(dir: &[u8], path: &'a [u8]) -> &'a [u8] {
    if dir.is_empty() { path } else { &path[dir.len() + 1..] }
}
/// Windows cannot tell a program from another file.
fn here_is(here: Hash, f: &Covered) -> bool {
    here == f.hash || WINDOWS && f.kind.version(blake3::Hash::from(here.0)) == f.hash
}
/// A command like `git commit` may have read the index before it was locked, and would write its old copy back as soon as it
/// can. While the lock is there, it fails instead.
fn wait_for_git(dir: &std::path::Path) {
    let start = Instant::now();
    let running = os::git_commands(dir);
    while !running.is_empty() && start.elapsed() < LAST_WAIT {
        let now = os::git_commands(dir);
        if !running.iter().any(|r| now.contains(r)) {
            break;
        }
        thread::sleep(Duration::from_millis(5))
    }
}
