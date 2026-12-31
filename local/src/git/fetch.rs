//! What a laptop needs before it can put a checkout or a branch in place: files that it has nowhere, and git's objects. All
//! of it is here before the core hears of the change, so nothing in the repository waits for the network.
use super::{landing::staged, objects::*, state::*};
use crate::{files::{self, Body, Kind, Open, Renamed}, large::Want, place::Place, Error, Result, WINDOWS};
use std::collections::{BTreeMap, HashMap, HashSet};
use syncia_core::{At, Body as _, Hash, Item as Offered, Path};

/// Objects are named by what is in them.
const NAMED: Hash = Hash([0; 32]);
/// The files of a repository that hold objects, with their sizes.
pub type ObjectFiles = Vec<(String, u64)>;

fn object(path: &[u8]) -> Option<(&[u8], &str)> {
    let at = path.windows(14).position(|w| w == b"/.git/objects/").map(|i| (i, i + 14)).or(path.starts_with(b".git/objects/").then_some((0, 13)))?;
    let name = std::str::from_utf8(&path[at.1..]).ok().filter(|n| good_name(n))?;
    Some((&path[..at.0], name))
}
fn named(dir: &[u8], name: &str) -> Vec<u8> {
    join(&join(dir, b".git/objects"), name.as_bytes())
}

impl Place {
    /// `None`: all is here, or it cannot be put in place anyway. `asks` says of which repositories the objects are needed.
    /// `coming`: its repository is new, and comes with the same batch.
    pub(crate) fn lacking_git(&mut self, offered: &Offered<Body>, coming: bool) -> Result<Option<Vec<Want>>> {
        let Some(body) = &offered.new else { return Ok(self.refuse(&offered.path, None)?.then(Vec::new)) };
        let (dir, what) = item(offered.path.bytes()).unwrap();
        if what != Item::Checkout && !coming && !self.repos.contains_key(dir) {
            return Ok(Some(vec![]));
        }
        let bytes = match body.bytes() {
            Some(bytes) => bytes.to_vec(),
            None => match self.side.read(&staged(offered.path.bytes(), &body.hash()))? {
                Some(file) => file.read()?,
                None => return Ok(None),
            },
        };
        if self.refuse(&offered.path, Some(&bytes))? {
            return Ok(Some(vec![]));
        }
        let (mut main, mut short) = (self.main_of(dir).to_vec(), vec![]);
        let (mut wants, ids) = match &what {
            Item::Checkout => {
                let Some(new) = Checkout::read(&bytes).filter(|c| c.files.iter().all(|f| crate::files::Tree::holds(&join(dir, &f.path), Kind::File))) else {
                    self.impossible.insert(offered.path.clone());
                    return Ok(Some(vec![]));
                };
                if let Some(of) = &new.of {
                    // The main folder comes first.
                    if !self.repos.contains_key(of) || self.links.contains_key(of) {
                        self.refused.insert(offered.path.clone(), format!("it is a worktree of {}, which is not here", String::from_utf8_lossy(of)));
                        return Ok(Some(vec![]));
                    }
                    main = of.clone()
                }
                short = [&b"sequencer/todo"[..], b"rebase-merge/git-rebase-todo"].iter().filter_map(|n| new.going_on.get(*n)).flat_map(|t| picks(t)).collect();
                (self.lacking_files(dir, &new)?, new.objects())
            }
            Item::Ref(_) => (vec![], bytes.split(|&b| b == b'\n').filter_map(|l| super::format::Oid::parse(l.get(41..81).unwrap_or(l))).collect()),
            _ => return Ok(None),
        };
        wants.sort_by(|a, b| a.path.cmp(&b.path));
        let objects = self.objects(&main)?;
        let mut all = self.side.stat(&partial(&main))?.is_none();
        for id in &ids {
            all = all && objects.has(&mut self.root, id)?
        }
        for hex in &short {
            all = all && objects.has_short(&mut self.root, hex)?
        }
        if !all {
            self.asks.insert(Path::new(&join(&main, b".git")));
        }
        Ok((!all || !wants.is_empty()).then_some(wants))
    }
    fn lacking_files(&mut self, dir: &[u8], new: &Checkout) -> Result<Vec<Want>> {
        let here: HashMap<Vec<u8>, Hash> = self.repos.get(dir).map(|r| r.now.files.iter().map(|f| (f.path.clone(), f.hash)).collect()).unwrap_or_default();
        let by_hash: HashMap<Hash, &Vec<u8>> = here.iter().map(|(p, h)| (*h, p)).collect();
        let mut wants = vec![];
        let left_alone: HashSet<Vec<u8>> = self.left_alone(dir, new)?.into_iter().map(|f| f.path).collect();
        for f in new.files.iter().filter(|f| !left_alone.contains(&f.path)) {
            let full = join(dir, &f.path);
            if here.get(&f.path) == Some(&f.hash) || self.side.stat(&staged(&full, &f.hash))?.is_some() {
                continue;
            }
            let want = Want { path: Path::new(&full), kind: f.kind, hash: f.hash, len: f.len };
            let twin = by_hash.get(&f.hash).map(|p| join(dir, p)).or((!here.contains_key(&f.path)).then_some(full));
            let same = match twin {
                Some(twin) if f.len <= self.options.large => match self.steady(&At::Live(Path::new(&twin)))? {
                    Some((_, body, true)) => body.bytes().map(|b| b.to_vec()),
                    _ => None,
                },
                _ => None,
            };
            // Also a file that has this name already: it may not stay as it is until then.
            if !same.map_or(Ok(false), |bytes| self.add_whole(&want, &bytes))? {
                wants.push(want)
            }
        }
        Ok(wants)
    }
    /// The repositories of which the other laptop has to say what objects it has.
    pub fn take_asks(&mut self) -> Vec<Path> {
        std::mem::take(&mut self.asks).into_iter().collect()
    }
    /// The repository whose objects this item needs, `X/.git`.
    pub fn objects_of(&self, path: &Path) -> Path {
        let dir = item(path.bytes()).unwrap().0;
        Path::new(&join(self.main_of(dir), b".git"))
    }
    /// Sender: all files with objects in this repository.
    pub fn object_files(&mut self, git: &Path) -> Result<ObjectFiles> {
        let Some((dir, Item::Checkout)) = item(git.bytes()) else { return Ok(vec![]) };
        if !self.repos.contains_key(dir) || self.covered(git.bytes()) {
            return Ok(vec![]);
        }
        let mut out = vec![];
        for name in self.objects(dir)?.files(&mut self.root)? {
            let parts = if name.starts_with("pack/") { vec![format!("{name}.idx"), format!("{name}.pack")] } else { vec![name] };
            for name in parts.into_iter().filter(|n| good_name(n)) {
                // A power cut can leave an empty one.
                if let Some(sig) = self.root.stat(&named(dir, &name))?.filter(|s| s.size > 0) {
                    out.push((name, sig.size))
                }
            }
        }
        Ok(out)
    }
    /// Receiver: the answer. Returns what to fetch.
    pub fn told_objects(&mut self, git: &Path, files: ObjectFiles) -> Result<Vec<Want>> {
        let Some((dir, Item::Checkout)) = item(git.bytes()) else { return Ok(vec![]) };
        self.told.insert(dir.to_vec(), files.into_iter().filter(|f| good_name(&f.0)).collect());
        self.next_objects(git)
    }
    /// What to fetch now. Nothing any more: all are in place.
    pub fn next_objects(&mut self, git: &Path) -> Result<Vec<Want>> {
        let dir = item(git.bytes()).unwrap().0;
        let Some(files) = self.told.get(dir).cloned() else { return Ok(vec![]) };
        let objects = self.objects(dir)?;
        let (mut wants, mut here) = (vec![], vec![]);
        for (name, len) in &files {
            let path = named(dir, name);
            let known = match loose_name(name.as_bytes()) {
                Some(id) => objects.has(&mut self.root, &id)?,
                None => self.root.stat(&path)?.is_some_and(|s| s.size > 0),
            };
            if known {
                continue;
            }
            let want = Want { path: Path::new(&path), kind: Kind::File, hash: NAMED, len: *len };
            if self.side.stat(&staged(&path, &NAMED))?.is_some() {
                here.push(path);
                continue;
            }
            // First what is in a pack, and then the pack if anything in it is new.
            if let Some(name) = name.strip_suffix(".pack") {
                let index = named(dir, &format!("{name}.idx"));
                let index = match self.side.read(&staged(&index, &NAMED))? {
                    Some(file) => file.read()?,
                    None if self.root.stat(&index)?.is_some_and(|s| s.size > 0) => vec![],
                    None => continue,
                };
                if !index.is_empty() && !objects.news(&mut self.root, index)? {
                    continue;
                }
            }
            wants.push(want)
        }
        if wants.is_empty() {
            self.told.remove(dir);
            self.place_objects(dir, here)?
        }
        Ok(wants)
    }
    /// They could not all be fetched, so the next round asks again.
    pub fn forget_told(&mut self) {
        self.told.clear()
    }
    /// Each one after all that it needs, so that a commit that is here is here with everything, whatever happens in between.
    fn in_order(&mut self, dir: &[u8], paths: Vec<Vec<u8>>) -> Result<Vec<Vec<u8>>> {
        let (mut out, mut commits, mut last) = (vec![], BTreeMap::new(), vec![]);
        let mut trees = vec![];
        for path in paths {
            let id = loose_name(path.strip_prefix(&named(dir, "")[..]).unwrap_or_default());
            let what = match (id, self.side.read(&staged(&path, &NAMED))?) {
                (Some(_), Some(file)) => needs(&file)?,
                _ => (0, vec![]),
            };
            match (what, id) {
                ((0, _), _) => out.push(path),
                ((1, _), _) => trees.push(path),
                ((2, parents), Some(id)) => drop(commits.insert(id, (path, parents))),
                _ => last.push(path),
            }
        }
        // An index comes after its pack.
        out.sort_by_key(|p| p.ends_with(b".idx"));
        out.extend(trees);
        while let Some(&first) = commits.keys().next() {
            let mut left = vec![first];
            while let Some(&id) = left.last() {
                match commits.get(&id).and_then(|c| c.1.iter().find(|p| commits.contains_key(p))) {
                    Some(&parent) => left.push(parent),
                    None => {
                        left.pop();
                        out.extend(commits.remove(&id).map(|c| c.0))
                    }
                }
            }
        }
        out.extend(last);
        Ok(out)
    }
    fn place_objects(&mut self, dir: &[u8], paths: Vec<Vec<u8>>) -> Result<()> {
        if self.options.read_only {
            return Ok(());
        }
        let paths = self.in_order(dir, paths)?;
        self.side.write(&partial(dir), dir, Kind::File)?;
        files::flush_hard(&mut self.side, self.options.pads)?;
        for path in &paths {
            self.step()?;
            let index = path.strip_suffix(b".idx").map(|p| [p, b".pack"].concat());
            if let Some(pack) = index {
                if self.root.stat(&pack)?.is_none() {
                    self.side.remove(&staged(path, &NAMED))?; // nothing in it was new
                    continue;
                }
            }
            if self.root.stat(path)?.is_some_and(|s| s.size == 0) {
                self.root.remove(path)? // left by a power cut
            }
            if !matches!(self.side.rename(&staged(path, &NAMED), Some(&mut self.root), path)?, Renamed::Yes(..)) {
                if self.root.stat(path)?.is_none() {
                    return Err(Error::new("a file of a repository is not where it was")); // Syncia's own folder is gone, or the like
                }
                self.side.remove(&staged(path, &NAMED))?
            }
        }
        files::flush(&mut self.root, &mut self.side)?;
        self.side.remove(&partial(dir))
    }

    /// Sender: a file of a repository that is not large.
    pub fn whole(&mut self, want: &Want) -> Result<Option<Vec<u8>>> {
        let Some(file) = self.version(&want.path, want.hash)? else { return Ok(None) };
        let sig = file.sig()?;
        let bytes = file.read()?;
        Ok((file.sig()? == sig).then_some(bytes))
    }
    /// Receiver. `false`: it is not what was asked for.
    pub fn add_whole(&mut self, want: &Want, bytes: &[u8]) -> Result<bool> {
        let right = match object(want.path.bytes()) {
            Some((_, name)) => whole(name, bytes),
            None => Body::new(want.kind, bytes.to_vec()).hash() == want.hash,
        };
        if right {
            // Written under another name first, because a file with this one is always whole.
            let to = staged(want.path.bytes(), &want.hash);
            if want.kind == Kind::Link && !WINDOWS {
                self.side.write(&to, bytes, Kind::Link)?
            } else {
                self.side.write(b"large/new", bytes, want.kind)?;
                self.side.set_kind(b"large/new", want.kind, None)?;
                self.side.remove(&to)?;
                self.side.rename(b"large/new", None, &to)?;
            }
        }
        Ok(right)
    }
    /// A file with objects that came in blocks.
    pub(crate) fn whole_object(want: &Want, file: &Open) -> Result<Option<bool>> {
        object(want.path.bytes()).map(|(_, name)| whole_file(name, file)).transpose()
    }
    /// `version` for what has no records of its own.
    pub(crate) fn version_git(&mut self, path: &Path, version: Hash) -> Result<Option<Option<Open>>> {
        if self.repos.is_empty() {
            return Ok(None);
        }
        if let Some((dir, _)) = object(path.bytes()) {
            let known = self.repos.contains_key(dir) && !self.covered(&join(dir, b".git"));
            return Ok(Some(if known { self.readable_now(path)? } else { None }));
        }
        if self.is_virtual(path) {
            let now = self.records.row(path)?.seen.is_some_and(|s| s.hash == version);
            return Ok(Some(if now { self.side.read(&manifest(path.bytes()))?.filter(|f| f.body(0, || true).is_ok_and(|b| b.is_some_and(|b| b.hash() == version))) } else { None }));
        }
        if !self.covered(path.bytes()) {
            return Ok(None);
        }
        let sig = self.repo_of(path.bytes()).and_then(|(dir, rest)| {
            let repo = &self.repos[dir];
            let i = repo.now.files.binary_search_by(|f| f.path[..].cmp(rest)).ok()?;
            repo.file(rest).filter(|_| repo.now.files[i].hash == version && repo.trouble.is_none()).map(|f| f.0)
        });
        let Some(sig) = sig else { return Ok(Some(None)) };
        Ok(Some(match self.readable_now(path)? {
            Some(file) if file.sig()? == sig => Some(file),
            _ => {
                self.forget_hidden(path);
                None
            }
        }))
    }
    /// The person's list hides it, and the other laptop needs it as it was before that. It is no part of the repository any more.
    fn forget_hidden(&mut self, path: &Path) {
        let Some((dir, rest)) = self.repo_of(path.bytes()).filter(|_| self.rules_hide(path.bytes())).map(|(d, r)| (d.to_vec(), r.to_vec())) else { return };
        if self.repos.get_mut(&dir).is_some_and(|r| r.drop_hidden(&rest)) {
            self.pending.insert(Path::new(&join(&dir, b".git")));
        }
    }
    /// Files here that the person's list hides, and git does not track. They stay as they are. One that is missing here comes like any
    /// other, or it would look deleted when the list changes again.
    pub(super) fn left_alone(&mut self, dir: &[u8], new: &Checkout) -> Result<Vec<Covered>> {
        let tracked: HashSet<&[u8]> = new.index.iter().flatten().map(|e| &e.path[..]).collect();
        let mut out = vec![];
        for f in new.files.iter().filter(|f| !tracked.contains(&f.path[..])) {
            let full = join(dir, &f.path);
            if self.rules_hide(&full) && self.root.stat(&full)?.is_some() {
                out.push(f.clone())
            }
        }
        Ok(out)
    }
}
