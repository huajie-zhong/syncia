//! How a repository is now: git's own files, and every file that belongs to the checkout.
use super::{format::*, ignored::Ignored, objects::Objects, worktrees::*};
use crate::{files::{Body, Kind}, os::{thread, time::Instant}, place::Place, Error, Result, WINDOWS};
use std::{collections::{BTreeMap, BTreeSet, HashMap, HashSet}, time::Duration};
use syncia_core::{At, Body as _, Hash, Path, Seen, Sig};

/// The content of `X/.git` for the core: one moment of a checkout. The same on both laptops if and only if both have the same.
#[derive(Clone, PartialEq, Eq, Default, Debug, serde::Serialize, serde::Deserialize)]
pub struct Checkout {
    /// What `HEAD` says: a branch or a commit.
    pub head: Vec<u8>,
    /// The commit of that branch. `None`: it has none yet, or no branch is open.
    pub tip: Option<Oid>,
    pub index: Option<Vec<Entry>>,
    /// A merge, a rebase and the like that is not finished.
    pub going_on: BTreeMap<Vec<u8>, Vec<u8>>,
    pub files: Vec<Covered>,
    /// For a worktree: the main folder of its repository.
    pub of: Option<Vec<u8>>,
    /// Branches and the like that the other laptop never had. Only if it deleted the repository: then this is another version, and a person
    /// decides.
    pub more: Vec<Vec<u8>>,
}
/// Only one laptop has the repository now, and that is not settled yet. Its branches and settings go or come with it: what happened to each of
/// them alone says nothing.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) enum Split {
    /// It is not here.
    Gone,
    /// It was not, and Syncia has just brought it back.
    Back,
    /// It is not on the other laptop.
    Here,
}
fn split(dir: &[u8]) -> String {
    format!("split {}", String::from_utf8_lossy(dir))
}
/// Where `more` is written down.
pub(super) fn more(dir: &[u8]) -> String {
    format!("more {}", String::from_utf8_lossy(dir))
}
#[derive(Clone, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Covered {
    /// Below the working directory.
    pub path: Vec<u8>,
    pub kind: Kind,
    pub hash: Hash,
    pub len: u64,
    /// It is not what the index has.
    pub changed: bool,
}
const MAGIC: &[u8] = b"syncia checkout 1\n";
impl Checkout {
    pub fn write(&self) -> Result<Vec<u8>> {
        Ok([MAGIC, &postcard::to_stdvec(self)?].concat())
    }
    /// Also from the other laptop, so no name may lead anywhere else.
    pub fn read(bytes: &[u8]) -> Option<Checkout> {
        let c: Checkout = postcard::from_bytes(bytes.strip_prefix(MAGIC)?).ok()?;
        let branch = c.branch().is_none_or(|b| b.starts_with(b"refs/heads/") && good_ref(b));
        let commit = c.branch().is_some() || Oid::parse(&c.head).is_some();
        let safe = c.files.iter().all(|f| !inside_git(&f.path)) && c.files.windows(2).all(|w| w[0].path < w[1].path) && c.going_on.keys().all(|k| going_on(k));
        let of = c.of.as_ref().is_none_or(|of| !inside_git(of) && !of.starts_with(b"/") && !of.split(|&b| b == b'/').any(|n| n == b".." || n == b"."));
        (branch && commit && safe && of).then_some(c)
    }
    pub fn branch(&self) -> Option<&[u8]> {
        self.head.strip_prefix(b"ref: ")
    }
    /// The commit that is checked out.
    pub fn commit(&self) -> Option<Oid> {
        if self.branch().is_some() { self.tip } else { Oid::parse(&self.head) }
    }
    /// All objects that it names itself.
    pub fn objects(&self) -> BTreeSet<Oid> {
        // Also what `--autostash` put aside, and where a rebase goes back to.
        let named = |name: &[u8]| name.ends_with(b"_HEAD") || name.starts_with(b"refs/") || name.rsplit(|&b| b == b'/').next().is_some_and(|n| COMMITS.contains(&n));
        let merge = self.going_on.iter().filter(|x| named(x.0)).flat_map(|x| x.1.split(|&b| b == b'\n')).filter_map(Oid::parse);
        let index = self.index.iter().flatten().filter(|e| e.flags & 2 == 0).map(|e| e.id);
        self.commit().into_iter().chain(merge).chain(index).collect()
    }
}
/// Commits that are still to be picked, with short names.
pub fn picks(todo: &[u8]) -> Vec<String> {
    let commands = ["pick", "p", "revert", "edit", "e", "reword", "r", "squash", "s", "fixup", "f", "merge", "m"];
    let line = |l: &str| {
        let mut words = l.split_whitespace();
        words.next().filter(|w| commands.contains(w))?;
        words.find(|w| !w.starts_with('-')).filter(|w| (4..=40).contains(&w.len()) && w.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))).map(|w| w.to_string())
    };
    String::from_utf8_lossy(todo).lines().filter_map(line).collect()
}
/// A folder of git's own is on the way, also as Windows may spell it.
pub fn inside_git(path: &[u8]) -> bool {
    path.split(|&b| b == b'/').any(|n| { let n = String::from_utf8_lossy(n).to_lowercase(); n.trim_end_matches(['.', ' ']) == ".git" || n.starts_with("git~") || n.starts_with(".git:") })
}
/// Files with nothing in them but the name of a commit.
const COMMITS: &[&[u8]] = &[b"autostash", b"MERGE_AUTOSTASH", b"onto", b"orig-head", b"stopped-sha", b"original-commit", b"head", b"abort-safety"];
const GOING_ON: &[&str] = &["MERGE_HEAD", "MERGE_AUTOSTASH", "MERGE_MSG", "MERGE_MODE", "SQUASH_MSG", "CHERRY_PICK_HEAD", "REVERT_HEAD", "REBASE_HEAD", "BISECT_LOG", "BISECT_START", "BISECT_TERMS", "BISECT_NAMES", "BISECT_EXPECTED_REV", "BISECT_ANCESTORS_OK"];
const GOING_ON_DIRS: &[&str] = &["rebase-merge", "rebase-apply", "sequencer", "refs/bisect", "refs/rewritten"];
pub(super) fn going_on(name: &[u8]) -> bool {
    let below = |dir: &&str| name.strip_prefix(dir.as_bytes()).is_some_and(|r| r.starts_with(b"/"));
    GOING_ON.iter().any(|n| n.as_bytes() == name) || GOING_ON_DIRS.iter().any(|d| below(&d)) && !inside_git(name)
}

fn kind_of(mode: u32) -> Kind {
    match mode {
        0o100755 => Kind::Program,
        0o120000 => Kind::Link,
        _ => Kind::File,
    }
}

/// What a path below `X/.git` is to the core.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Item {
    Checkout,
    /// A branch that is not open, a tag, a note or the stash.
    Ref(Vec<u8>),
    Config,
    /// An ordinary file: `info/exclude`.
    File,
    /// Never synced.
    Own,
}
/// The folder of the repository, and what this path is in it.
pub fn item(path: &[u8]) -> Option<(&[u8], Item)> {
    let (dir, rest) = if path.starts_with(b".git") && matches!(path.get(4), None | Some(b'/')) {
        (&path[..0], &path[4..])
    } else {
        let at = path.windows(5).enumerate().position(|(at, w)| w == b"/.git" && matches!(path.get(at + 5), None | Some(b'/')))?;
        (&path[..at], &path[at + 5..])
    };
    Some((dir, match rest.split_first() {
        None => Item::Checkout,
        Some((b'/', b"config")) => Item::Config,
        Some((b'/', b"info/exclude" | b"info/attributes")) => Item::File,
        Some((b'/', name)) if ref_item(name) => Item::Ref(name.into()),
        Some((b'/', _)) => Item::Own,
        Some(_) => return None,
    }))
}
pub(super) fn ref_item(name: &[u8]) -> bool {
    name == b"refs/stash" || good_ref(name) && ["refs/heads/", "refs/tags/", "refs/notes/"].iter().any(|d| name.starts_with(d.as_bytes()))
}
pub fn join(dir: &[u8], name: &[u8]) -> Vec<u8> {
    if dir.is_empty() { name.into() } else { [dir, b"/", name].concat() }
}

/// Git's own files at one moment, as they are on disk.
#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct Raw {
    pub files: BTreeMap<Vec<u8>, Vec<u8>>,
}
impl Raw {
    pub fn get(&self, name: &[u8]) -> Option<&[u8]> {
        self.files.get(name).map(|f| &f[..])
    }
    /// Every branch and the like, by name.
    pub fn refs(&self) -> BTreeMap<Vec<u8>, Oid> {
        let mut all = packed(self.get(b"packed-refs").unwrap_or_default());
        let loose = || self.files.iter().filter(|f| f.0.starts_with(b"refs/"));
        all.extend(loose().filter_map(|(name, text)| Some((name.clone(), Oid::parse(text.trim_ascii())?))));
        // A name for another branch.
        for (name, mut text) in loose() {
            for _ in 0..5 {
                let Some(to) = text.strip_prefix(b"ref:").map(|t| t.trim_ascii()) else { break };
                if let Some(&id) = all.get(to) {
                    all.insert(name.clone(), id);
                    break;
                }
                let Some(next) = self.files.get(to) else { break };
                text = next
            }
        }
        all
    }
}
/// A file as it was when it was last read.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Known {
    sig: (u64, i64, i64, u64),
    kind: Kind,
    hash: Hash,
    len: u64,
    /// What git calls it, also with the line ends of Linux.
    ids: [Oid; 2],
}
impl Known {
    fn sig(&self) -> Sig {
        let (size, modified, changed, file) = self.sig;
        Sig { size, modified, changed, file }
    }
}
/// One repository, as it was at the last look.
#[derive(Default)]
pub struct Repo {
    files: HashMap<Vec<u8>, Known>,
    /// Git's files with their signatures, so that they are only read again if they changed.
    read: HashMap<Vec<u8>, (Sig, Vec<u8>)>,
    ignored: Ignored,
    lists: BTreeMap<Vec<u8>, Vec<u8>>,
    tracked: HashSet<Vec<u8>>,
    /// Tracked in spite of a name that Syncia ignores: no change of these is reported.
    unseen: Vec<Vec<u8>>,
    pub raw: Raw,
    pub now: Checkout,
    /// As the core sees it.
    pub bytes: Vec<u8>,
    pub seen: Option<Seen>,
    pub refs: BTreeMap<Vec<u8>, Vec<u8>>,
    /// Everything has to be looked at, or these.
    all: bool,
    some: BTreeSet<Vec<u8>>,
    pub stale: bool,
    gone: bool,
    /// Its worktrees.
    pub trees: Vec<Tree>,
    /// Why it cannot be synced.
    pub trouble: Option<String>,
}
impl Repo {
    pub fn new() -> Self {
        Repo { all: true, stale: true, ..Repo::default() }
    }
    /// This file belongs to the checkout, also if there is none now.
    fn covers(&self, path: &[u8]) -> bool {
        self.tracked.contains(path) || !self.ignored.file(path)
    }
    /// It is looked at again. `None`: at everything in it.
    pub fn touch(&mut self, path: Option<&[u8]>) {
        self.stale = true;
        match path {
            Some(path) => drop(self.some.insert(path.into())),
            None => self.all = true,
        }
    }
    /// The person's list hides it here, and this is what the other laptop knows of it.
    pub(super) fn adopt(&mut self, f: &Covered) {
        let sig = (0, 0, 0, 0);
        self.files.insert(f.path.clone(), Known { sig, kind: f.kind, hash: f.hash, len: f.len, ids: [Oid([0; 20]); 2] });
    }
    pub(super) fn drop_hidden(&mut self, path: &[u8]) -> bool {
        let gone = !self.tracked.contains(path) && self.files.remove(path).is_some();
        self.stale |= gone;
        gone
    }
    pub(super) fn tracks(&self, path: &[u8]) -> bool { self.tracked.contains(path) }
    pub fn file(&self, path: &[u8]) -> Option<(Sig, Hash)> {
        self.files.get(path).map(|k| (k.sig(), k.hash))
    }
    pub fn files(&self) -> impl Iterator<Item = (&[u8], Sig)> {
        self.files.iter().map(|(p, k)| (&p[..], k.sig()))
    }
    /// Of git's own files.
    pub fn sigs(&self) -> impl Iterator<Item = (&[u8], Sig)> {
        self.read.iter().map(|(p, r)| (&p[..], r.0))
    }
    /// The times of the file in this laptop's index are worth keeping for an entry that stays.
    pub fn stats(&self) -> HashMap<(Vec<u8>, u8), (Entry, Stat)> {
        let (Some(raw), Some((sig, _))) = (self.raw.get(b"index"), self.read.get(&b"index"[..])) else { return HashMap::new() };
        let written = if WINDOWS { sig.modified / 10_000_000 - 11_644_473_600 } else { sig.modified / 1_000_000_000 };
        // As git does: what was saved in the second in which the index was written may have changed since.
        let sure = |s: &Stat| (s[2] as i64) < written;
        read_index(raw).map_or(HashMap::new(), |i| i.entries.into_iter().filter(|e| sure(&e.1)).map(|e| ((e.0.path.clone(), e.0.stage), e)).collect())
    }
}
fn busy(what: &str) -> Error {
    Error { what: what.into(), one_file: true, elsewhere: false }
}

impl Place {
    /// The repository that a path is in: the innermost one.
    pub(crate) fn repo_of<'a>(&self, path: &'a [u8]) -> Option<(&'a [u8], &'a [u8])> {
        if self.repos.is_empty() {
            return None;
        }
        let ends = (0..path.len()).rev().filter(|&i| path[i] == b'/');
        for end in ends {
            if self.repos.contains_key(&path[..end]) {
                return Some((&path[..end], &path[end + 1..]));
            }
        }
        self.repos.contains_key(&b""[..]).then_some((&path[..0], path))
    }
    /// It is not synced by itself, because it is a part of a checkout, or git's own.
    pub(crate) fn covered(&self, path: &[u8]) -> bool {
        if let Some((dir, what)) = item(path) {
            if what != Item::Checkout && self.splits.contains_key(dir) {
                return true;
            }
            return match (what, self.repos.get(dir)) {
                (Item::Own, _) => true,
                (_, Some(repo)) if repo.trouble.is_some() => true,
                (Item::Ref(name), Some(_)) => self.holder(dir, &name).is_some(),
                _ => false,
            };
        }
        if inside_git(path) {
            return true;
        }
        match self.repo_of(path) {
            Some((dir, rest)) => {
                let repo = &self.repos[dir];
                repo.trouble.is_some() || repo.seen.is_none() || repo.covers(rest)
            }
            None => self.apart.iter().any(|dir| path.strip_prefix(&dir[..]).is_some_and(|r| r.starts_with(b"/"))),
        }
    }
    /// Its records can go: it is covered for good, and not only while nobody can look into the repository.
    pub(crate) fn covered_now(&self, path: &[u8]) -> Result<bool> {
        let dir = item(path).map(|i| i.0).or_else(|| self.repo_of(path).map(|r| r.0));
        if !dir.and_then(|d| self.repos.get(d)).is_some_and(|r| r.trouble.is_none() && r.seen.is_some()) || !self.covered(path) {
            return Ok(false);
        }
        if self.together(path)? {
            return Ok(true);
        }
        if item(path).is_some_and(|(dir, _)| self.splits.contains_key(dir)) {
            return Ok(false);
        }
        // What both had of the open branch stays known. Once another one is open here, that tells what happened to it meanwhile, and the
        // other laptop may not have opened it at all.
        if matches!(item(path), Some((_, Item::Ref(_)))) {
            let row = self.records.row(&Path::new(path))?;
            // A deletion may have arrived there already, so that is told to the end: until both have this branch open.
            let both = || Ok::<_, Error>(!self.open_checkout(path)?);
            return Ok(row.odd() || row.changed() && (row.here().is_some() || both()?) || self.moved_on(path)?.is_some());
        }
        Ok(true)
    }
    /// There is something unfinished about the checkout that has this branch open.
    fn open_checkout(&self, path: &[u8]) -> Result<bool> {
        let Some((dir, Item::Ref(name))) = item(path) else { return Ok(false) };
        let dir = self.holder(dir, &name).unwrap_or(dir.to_vec());
        Ok(self.records.row(&Path::new(&join(&dir, b".git")))?.open())
    }
    /// A branch that was deleted here, and is open now. If the other laptop still has it, that is a part of the question about the
    /// repository (`end_moot`), and the deletion is not told any more.
    pub(crate) fn opened_again(&self, path: &Path) -> bool {
        matches!(item(path.bytes()), Some((dir, Item::Ref(_))) if !self.splits.contains_key(dir)) && self.covered(path.bytes()) && self.open_checkout(path.bytes()).unwrap_or(false)
    }
    /// What both have of the open branch, if they agreed about its repository since they did about the branch by itself.
    pub(crate) fn moved_on(&self, path: &[u8]) -> Result<Option<Hash>> {
        let Some((dir, Item::Ref(name))) = item(path) else { return Ok(None) };
        let known = self.records.row(&Path::new(path))?.agreed.flatten();
        if known.is_none() || !self.covered(path) || self.splits.contains_key(dir) || self.open_checkout(path)? {
            return Ok(None);
        }
        let tip = self.agreed_tip(dir, &[b"ref: ", &name[..]].concat())?;
        Ok(tip.map(|id| Body::new(Kind::File, format!("{id}\n").into_bytes()).hash()).filter(|h| Some(*h) != known))
    }
    /// It belongs to a repository that both have again. Then it counts as new, and the laptop that has it sends it.
    pub(crate) fn together(&self, path: &[u8]) -> Result<bool> {
        let Some((dir, what)) = item(path) else { return Ok(false) };
        let split = self.splits.get(dir).is_some_and(|s| *s != Split::Gone);
        Ok(split && what != Item::Checkout && self.repos.contains_key(dir) && !self.records.row(&Path::new(&join(dir, b".git")))?.open())
    }
    pub(crate) fn load_splits(&mut self) -> Result<()> {
        for name in self.records.metas("split ")? {
            if let Some(how) = self.records.meta(&name)?.and_then(|b| postcard::from_bytes(&b).ok()) {
                self.splits.insert(name.as_bytes()[6..].to_vec(), how);
            }
        }
        Ok(())
    }
    pub(crate) fn set_split(&mut self, dir: &[u8], how: Option<Split>) -> Result<()> {
        if self.splits.get(dir).copied() == how {
            return Ok(());
        }
        match how {
            Some(how) => {
                self.splits.insert(dir.into(), how);
                self.records.set_meta(&split(dir), &postcard::to_stdvec(&how)?)
            }
            None => {
                self.splits.remove(dir);
                self.records.forget_meta(&split(dir))
            }
        }
    }
    /// After a look, and before the core reads what that found. What else is to be looked at now is returned.
    pub(crate) fn note_splits(&mut self, changed: &[Path]) -> Result<Vec<Path>> {
        let open: Vec<Path> = self.records.open_rows()?.into_iter().map(|r| r.0).collect();
        let dirs: BTreeSet<Vec<u8>> = changed.iter().chain(&open).filter_map(|p| Some(item(p.bytes())?.0.to_vec())).chain(self.splits.keys().cloned()).collect();
        let mut again = vec![];
        for dir in dirs {
            let git = join(&dir, b".git");
            let row = self.records.row(&Path::new(&git))?;
            let was = self.splits.get(&dir).copied();
            let how = if !self.repos.contains_key(&dir) {
                (row.open() || row.here().is_some()).then_some(Split::Gone)
            } else if row.card == Some(None) {
                Some(was.filter(|w| *w == Split::Back).unwrap_or(Split::Here))
            } else if !row.open() {
                was.filter(|w| *w != Split::Gone)
            } else {
                // Another one is there now, or here: a person made it.
                was.filter(|w| *w == Split::Back || *w == Split::Here && row.card.is_none())
            };
            if was.is_some() && how.is_none() {
                again.extend(self.records.below(&git)?.into_iter().filter(|p| p.bytes() != git))
            }
            self.set_split(&dir, how)?
        }
        Ok(again)
    }
    pub(crate) fn is_repo(&mut self, dir: &[u8]) -> Result<bool> {
        Ok(match self.dot(dir) {
            // A program has it open: it is still what it was.
            Err(e) if e.one_file => self.repos.contains_key(dir),
            Err(e) => return Err(e),
            Ok(Dot::Broken) => true,
            Ok(Dot::Main) => {
                self.links.remove(dir);
                true
            }
            Ok(Dot::Worktree(link)) => {
                self.links.insert(dir.into(), link);
                true
            }
            Ok(Dot::Other | Dot::Nothing) => false,
        })
    }
    /// Which of these folders are repositories. `top`: all others below it are not there any more.
    pub(crate) fn find_repos(&mut self, top: &[u8], dirs: Vec<Vec<u8>>) -> Result<()> {
        let mut now = BTreeSet::new();
        self.apart.retain(|d| !below(top, d));
        for dir in dirs {
            let git = join(&dir, b".git");
            let repo = self.is_repo(&dir);
            if repo.as_ref().is_ok_and(|r| *r) || repo.as_ref().is_err_and(|e| e.one_file && self.repos.contains_key(&dir)) {
                now.insert(dir);
            } else if matches!(self.root.stat(&git), Ok(Some(_))) {
                self.apart.insert(dir); // a submodule, or the worktree of something that is not here
            }
        }
        self.repos.retain(|d, _| now.contains(d) || !below(top, d));
        self.links.retain(|d, _| now.contains(d) || !below(top, d));
        for dir in now {
            if !self.repos.contains_key(&dir) {
                self.pending.insert(Path::new(&join(&dir, b".git")));
                // Another branch is open now.
                let main = self.main_of(&dir).to_vec();
                self.repos.get_mut(&main).into_iter().for_each(|r| r.stale = true);
                self.repos.insert(dir, Repo::new());
            }
        }
        Ok(())
    }
    /// The system named this. `true`: it belongs to a repository, and is looked at with it.
    pub(crate) fn mark_repo(&mut self, path: &[u8], moved: bool) -> bool {
        // Its folder, or one that this is in: another one may have come to its place.
        for (dir, repo) in self.repos.iter_mut().filter(|r| moved && (r.0 == path || below(path, r.0))) {
            repo.touch(None);
            self.pending.insert(Path::new(&join(dir, b".git")));
        }
        if let Some((dir, what)) = item(path) {
            if let Some(repo) = self.repos.get_mut(dir) {
                repo.stale = true;
                let git = join(dir, b".git");
                self.pending.insert(Path::new(&git));
                self.mark_trees(dir, path.get(git.len() + 1..).unwrap_or_default());
                // A worktree that came or went.
                let main = self.main_of(dir).to_vec();
                self.repos.get_mut(&main).into_iter().for_each(|r| r.stale = true)
            } else {
                self.all = true // a new one
            }
            if let (Item::Checkout, true) = (&what, moved) {
                self.all = true
            }
            return what != Item::File;
        }
        let Some((dir, rest)) = self.repo_of(path) else { return false };
        let (dir, rest) = (dir.to_vec(), rest.to_vec());
        let repo = self.repos.get_mut(&dir).unwrap();
        let covers = repo.covers(&rest);
        repo.touch((rest.rsplit(|&b| b == b'/').next() != Some(b".gitignore")).then_some(&rest));
        self.pending.insert(Path::new(&join(&dir, b".git")));
        covers && !moved
    }
    pub fn has_repos(&self) -> bool {
        !self.repos.is_empty()
    }
    /// What the core knows this file as: itself, or the repository that it belongs to.
    pub fn item_of(&self, path: &Path) -> Path {
        match self.repo_of(path.bytes()) {
            Some((dir, _)) if self.covered(path.bytes()) => Path::new(&join(dir, b".git")),
            _ => path.clone(),
        }
    }
    /// Why this is not synced now, if that is known.
    pub fn why(&self, path: &Path) -> Option<&str> {
        if let Some(why) = self.refused.get(path) {
            return Some(why);
        }
        let (dir, _) = item(path.bytes())?;
        if self.apart.contains(dir) {
            return Some("a submodule, or a worktree of a repository that is not synced");
        }
        self.repos.get(dir)?.trouble.as_deref().or(self.git_errors.get(dir).map(|e| &**e))
    }
    /// Every file that belongs to a repository, with its time.
    pub(crate) fn covered_files(&self) -> impl Iterator<Item = (Vec<u8>, Sig)> + '_ {
        self.repos.iter().flat_map(|(dir, repo)| repo.files().map(move |(p, sig)| (join(dir, p), sig)))
    }
    /// All items of all repositories below `top`.
    pub(crate) fn repo_items(&mut self, top: &[u8]) -> Result<Vec<Vec<u8>>> {
        let mut out = vec![];
        for dir in self.repos.keys().filter(|d| below(top, d)).cloned().collect::<Vec<_>>() {
            match self.look_into(&dir) {
                Err(e) if !e.one_file => return Err(e),
                _ => out.extend(self.items_of(&dir)), // what cannot be read now is still known
            }
        }
        Ok(out)
    }
    fn items_of(&self, dir: &[u8]) -> Vec<Vec<u8>> {
        let git = join(dir, b".git");
        let Some(repo) = self.repos.get(dir).filter(|r| r.trouble.is_none() && r.seen.is_some()) else { return vec![] };
        let files = [&b"config"[..], b"info/exclude", b"info/attributes"].into_iter().filter(|f| repo.now.of.is_none() && repo.raw.get(f).is_some());
        [git.clone()].into_iter().chain(files.chain(repo.refs.keys().map(|k| &k[..])).map(|n| join(&git, n))).collect()
    }
    /// Content and signature of an item that is no file. `None`: it is not there.
    pub(crate) fn virtual_file(&mut self, path: &[u8]) -> Result<Option<(Seen, Body)>> {
        let Some((dir, what)) = item(path) else { return Ok(None) };
        // Before the first look at everything nobody has named it yet.
        if !self.repos.contains_key(dir) {
            if !self.is_repo(dir)? {
                return Ok(None);
            }
            self.repos.insert(dir.into(), Repo::new());
        }
        self.look_into(dir)?;
        let Some(repo) = self.repos.get(dir) else { return Ok(None) };
        if let Some(why) = &repo.trouble {
            return Err(busy(why));
        }
        let seen = if what == Item::Checkout { repo.seen } else { None };
        let Some(bytes) = self.content(path) else { return Ok(None) };
        let body = Body::new(Kind::File, bytes);
        let seen = seen.unwrap_or_else(|| made_up(&body));
        // The other laptop fetches it in blocks.
        let body = match body.bytes() {
            Some(bytes) if body.len() > self.options.large => {
                self.side.replace(&manifest(path), bytes)?;
                Body::large(Kind::File, body.hash(), body.len())
            }
            _ => body,
        };
        Ok(Some((seen, body)))
    }

    /// The whole of it, as it was at the last look.
    pub(crate) fn content(&self, path: &[u8]) -> Option<Vec<u8>> {
        let (dir, what) = item(path)?;
        let repo = self.repos.get(dir)?;
        match what {
            Item::Checkout => Some(repo.bytes.clone()),
            Item::Ref(name) => repo.refs.get(&name).cloned(),
            Item::Config if repo.now.of.is_some() => None,
            Item::Config => Some(shared_config(repo.raw.get(b"config").unwrap_or_default())).filter(|c| !c.is_empty()),
            Item::File | Item::Own => None,
        }
    }

    /// Nobody tells what changes, so everything in them is looked at.
    pub(crate) fn touch_repos(&mut self) {
        self.repos.values_mut().for_each(|r| r.touch(None))
    }
    pub(crate) fn forget_files(&mut self) {
        for repo in self.repos.values_mut() {
            repo.files.clear();
            repo.touch(None)
        }
    }
    /// The next round looks at those files that nobody tells about.
    pub(crate) fn touch_unseen(&mut self) {
        for repo in self.repos.values_mut().filter(|r| !r.unseen.is_empty()) {
            repo.stale = true
        }
    }
    /// What is known about its files now that the program ends. Without that the next start only takes longer.
    pub(crate) fn save_repos(&mut self) {
        for (dir, repo) in self.repos.iter().filter(|r| r.1.seen.is_some()) {
            let bytes = postcard::to_stdvec(&repo.files).unwrap_or_default();
            let _ = self.side.write(&cache(dir), &[blake3::hash(&bytes).as_bytes(), &bytes[..]].concat(), Kind::File);
        }
    }
    /// Brings what is known of a repository up to date, if anything was reported since. It is a moment that really existed: every file is
    /// older than the clock when it was read, and nothing changed until all were read.
    pub(crate) fn look_into(&mut self, dir: &[u8]) -> Result<()> {
        if self.gathering {
            return Ok(());
        }
        self.gathering = true;
        let r = self.look_long(dir);
        self.gathering = false;
        if let (Err(e), Some(repo)) = (&r, self.repos.get_mut(dir)) {
            if e.one_file {
                repo.stale = true;
                self.denied.insert(Path::new(&join(dir, b".git")));
                self.git_errors.insert(dir.into(), e.what.clone());
            }
        } else {
            self.git_errors.remove(dir);
        }
        r
    }
    fn look_long(&mut self, dir: &[u8]) -> Result<()> {
        let start = Instant::now();
        loop {
            self.gather()?;
            match self.repos.get(dir) {
                Some(repo) if repo.stale => {}
                _ => return Ok(()),
            }
            let why = match self.look_once(dir) {
                Ok(None) => return Ok(()),
                Ok(Some(why)) => why,
                Err(e) => return Err(e),
            };
            if start.elapsed() > self.options.patience {
                // Left by a power cut, and it stays like that until somebody repairs it.
                if let (true, Some(repo)) = (why.contains("damaged"), self.repos.get_mut(dir)) {
                    self.mixed.set(self.mixed.get() || repo.trouble.is_none());
                    (repo.trouble, repo.stale) = (Some(why.into()), false);
                    return Ok(());
                }
                return Err(busy(why));
            }
            thread::sleep(Duration::from_millis(3))
        }
    }
    /// `Some`: it changed meanwhile, or git is at work.
    fn look_once(&mut self, dir: &[u8]) -> Result<Option<&'static str>> {
        let begin = Instant::now();
        let git = join(dir, b".git");
        let trouble = match self.dot(dir)? {
            Dot::Worktree(link) => {
                let own = link.own();
                self.links.insert(dir.into(), link);
                let begun = self.root.stat(&join(&own, b"locked"))?.is_some() && self.root.stat(&join(&own, b"index"))?.is_none();
                begun.then_some(UNFINISHED)
            }
            Dot::Broken => Some(BROKEN),
            _ => {
                self.links.remove(dir);
                None
            }
        };
        if let Some(why) = trouble {
            let repo = self.repos.get_mut(dir).unwrap();
            self.mixed.set(self.mixed.get() || repo.trouble.is_none());
            (repo.trouble, repo.stale) = (Some(why.into()), false);
            return Ok(None);
        }
        let Some(raw) = self.raw(dir)? else { return Ok(Some("git is at work")) };
        if raw.get(b"HEAD").is_none() && !self.is_repo(dir)? {
            self.repos.remove(dir);
            self.links.remove(dir);
            self.all = true;
            return Ok(None);
        }
        let mut repo = self.repos.remove(dir).unwrap();
        let r = self.look_with(dir, &git, &mut repo, raw, begin);
        if !repo.gone {
            self.repos.insert(dir.to_vec(), repo);
        }
        r
    }
    fn look_with(&mut self, dir: &[u8], git: &[u8], repo: &mut Repo, raw: Raw, begin: Instant) -> Result<Option<&'static str>> {
        let trouble = |raw: &Raw| {
            let lfs = raw.get(b"LFS").is_some();
            let config = unsupported(raw.get(b"config").unwrap_or_default());
            let index = raw.get(b"index").and_then(|i| read_index(i).err());
            config.or(index).or(lfs.then_some("Git LFS")).or(raw.get(b"shallow").map(|_| "only a part of the history")).or(raw.get(b"objects/info/alternates").map(|_| "objects in another folder"))
        };
        if let Some(why) = trouble(&raw) {
            if why.contains("damaged") {
                return Ok(Some(why));
            }
            repo.trouble = Some(why.into());
            (repo.raw, repo.stale) = (raw, false);
            return Ok(None);
        }
        let index = raw.get(b"index").map(|i| read_index(i).map(|i| i.entries.into_iter().map(|e| e.0).collect::<Vec<_>>()).unwrap());
        let tracked: HashSet<Vec<u8>> = index.iter().flatten().map(|e| e.path.clone()).collect();
        let head = raw.get(b"HEAD").unwrap_or_default().trim_ascii().to_vec();
        let now = Checkout { head, ..Checkout::default() };
        if now.branch().is_none_or(|b| !good_ref(b)) && Oid::parse(&now.head).is_none() {
            return Ok(Some("git's file HEAD is damaged"));
        }
        // A file changes sides: from now on it is synced with the repository, or no longer.
        let exclude = raw.get(b"info/exclude").unwrap_or_default().to_vec();
        let first = repo.seen.is_none();
        if first && !self.crashed {
            let known = self.side.read(&cache(dir))?.map(|f| f.read()).transpose()?.and_then(|b| {
                let (sum, bytes) = b.split_at_checked(32)?;
                (sum == blake3::hash(bytes).as_bytes()).then(|| postcard::from_bytes(bytes).ok()).flatten()
            });
            // Unless it was put in place just now.
            let adopted = std::mem::replace(&mut repo.files, known.unwrap_or_default());
            repo.files.extend(adopted)
        }
        let mut switched = now.branch() != repo.now.branch();
        if first || repo.all || repo.raw.get(b"info/exclude").unwrap_or_default() != exclude {
            repo.all = true
        } else if tracked != repo.tracked {
            switched |= tracked.symmetric_difference(&repo.tracked).any(|p| repo.ignored.file(p))
        }
        let mut names: BTreeSet<Vec<u8>>;
        if repo.all {
            let found = self.walk(dir)?;
            let mut lists = BTreeMap::new();
            for p in found.iter().filter(|p| p.rsplit(|&b| b == b'/').next() == Some(b".gitignore")) {
                let text = self.root.read(&join(dir, p))?.map(|f| f.read()).transpose()?.unwrap_or_default();
                lists.insert(p[..p.len() - 10].strip_suffix(b"/").unwrap_or(&p[..p.len() - 10]).to_vec(), text);
            }
            if lists != repo.lists || first || repo.raw.get(b"info/exclude").unwrap_or_default() != exclude {
                repo.ignored = Ignored::new(&exclude, false);
                lists.iter().for_each(|(at, text)| repo.ignored.add(at, text));
                (repo.lists, switched) = (lists, true)
            }
            names = found;
            names.extend(repo.files.keys().cloned());
        } else {
            names = repo.some.clone();
            for p in &repo.some {
                // It may be a folder, or one that is gone.
                names.extend(self.walk(&join(dir, p))?.into_iter().map(|q| join(p, &q)));
                let inside = [&p[..], b"/"].concat();
                names.extend(repo.files.keys().filter(|q| q.starts_with(&inside)).cloned())
            }
            names.extend(repo.unseen.iter().cloned())
        }
        // One that the person's list hid until now may be another one by now.
        names.extend(tracked.difference(&repo.tracked).filter(|p| self.rules_hide(&join(dir, p))).cloned());
        let before = std::mem::replace(&mut repo.tracked, tracked);
        // Those that are gone from the index, or new in it.
        names.extend(repo.tracked.iter().filter(|p| !repo.files.contains_key(*p)).cloned());
        repo.unseen = repo.tracked.iter().filter(|p| crate::ignore::ignored_path(p)).cloned().collect();
        names.retain(|p| !p.is_empty() && !inside_git(p));
        let mut looked = vec![];
        for p in names {
            let full = join(dir, &p);
            let inner = self.repo_of(&full).is_some_and(|(d, _)| d.len() > dir.len()) || self.apart.iter().any(|d| below(d, &full));
            if inner || !repo.covers(&p) {
                repo.files.remove(&p);
                continue;
            }
            // It counts as it was before the person's list hid it, so a new list is no change of the repository.
            if !repo.tracked.contains(&p) && !before.contains(&p) && self.rules_hide(&full) {
                continue;
            }
            match (self.root.stat(&full)?, repo.files.get(&p)) {
                (None, _) => drop(repo.files.remove(&p)),
                (Some(sig), Some(known)) if known.sig() == sig => {}
                _ => match self.known(&full)? {
                    None => drop(repo.files.remove(&p)),
                    Some(Some(known)) => drop(repo.files.insert(p.clone(), known)),
                    Some(None) => return Ok(Some("a file in it keeps changing")),
                },
            }
            looked.push((full, repo.files.get(&p).map(|k| k.sig())))
        }
        // Not before the clock of the file system has gone on, or a change right after the first look would not show.
        let rest = Duration::from_millis(5).saturating_sub(begin.elapsed());
        if !rest.is_zero() {
            thread::sleep(rest)
        }
        // What was marked so far was looked at. Everything new counts for the next try.
        let (some, all) = (std::mem::take(&mut repo.some), std::mem::take(&mut repo.all));
        let old = std::mem::replace(&mut repo.stale, false);
        self.repos.insert(dir.to_vec(), std::mem::take(repo));
        let again = self.gather();
        let still = self.repos.remove(dir);
        let gone = still.is_none(); // moved away, or deleted
        *repo = still.unwrap_or_default();
        repo.gone = gone;
        again?;
        if gone {
            return Ok(None);
        }
        let mut same = !repo.stale && self.raw(dir)? == Some(raw.clone());
        for (full, sig) in &looked {
            same = same && self.root.stat(full)? == *sig
        }
        if !same {
            repo.some.extend(some);
            repo.all |= all;
            repo.stale |= old;
            return Ok(Some("files in it keep changing"));
        }
        let refs = raw.refs();
        let entries: HashMap<&[u8], &Entry> = index.iter().flatten().filter(|e| e.stage == 0).map(|e| (&e.path[..], e)).collect();
        let covered = |(p, k): (&Vec<u8>, &Known)| {
            let entry = entries.get(&p[..]);
            // Windows does not know what a file is, but git remembers it.
            let kind = match entry.map(|e| e.mode) {
                Some(0o100755) if WINDOWS => Kind::Program,
                Some(0o120000) if WINDOWS => Kind::Link,
                _ => k.kind,
            };
            let hash = if WINDOWS { kind.version(blake3::Hash::from(k.hash.0)) } else { k.hash };
            Covered { path: p.clone(), kind, hash, len: k.len, changed: !entry.is_some_and(|e| k.ids.contains(&e.id) && (WINDOWS || k.kind == kind_of(e.mode))) }
        };
        let mut files: Vec<Covered> = repo.files.iter().map(covered).collect();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        let going_on = raw.files.iter().filter(|f| going_on(f.0)).map(|f| (f.0.clone(), f.1.clone())).collect();
        let more: Vec<Vec<u8>> = self.records.meta(&more(dir))?.and_then(|b| postcard::from_bytes(&b).ok()).unwrap_or_default();
        let of = self.links.get(dir).map(|l| l.main.clone());
        let trees = if of.is_none() { self.trees(dir, &raw)? } else { vec![] };
        let opened = |trees: &[Tree]| trees.iter().map(|t| (t.dir.clone(), t.branch.clone())).collect::<Vec<_>>();
        switched |= opened(&trees) != opened(&repo.trees);
        repo.trees = trees;
        let now = Checkout { tip: now.branch().and_then(|b| refs.get(b).copied()), index, going_on, files, of, more, ..now };
        let held = |name: &Vec<u8>| now.branch() == Some(name) || repo.trees.iter().any(|t| t.dir.is_some() && t.branch.as_ref() == Some(name));
        repo.refs = refs.into_iter().filter(|(name, _)| now.of.is_none() && ref_item(name) && !held(name) && name != b"refs/stash").map(|(name, id)| (name, format!("{id}\n").into_bytes())).collect();
        if let Some(log) = raw.get(b"logs/refs/stash").filter(|_| raw.refs().contains_key(&b"refs/stash"[..])) {
            repo.refs.insert(b"refs/stash".to_vec(), log.to_vec());
        }
        let bytes = now.write()?;
        let hash = Hash(*blake3::hash(&bytes).as_bytes());
        if repo.trouble.take().is_some() || switched {
            // Files that belong to no repository now, or that have records of their own and should not.
            self.all |= !first;
            self.mixed.set(true)
        }
        repo.seen = Some(made_up(&Body::new(Kind::File, bytes.clone())));
        debug_assert_eq!(repo.seen.map(|s| s.hash), Some(hash));
        // What the core sees of the others may have changed too.
        for name in repo.refs.keys().chain(raw.refs().keys().filter(|_| now.of.is_none())).map(|k| &k[..]).chain([&b"config"[..], b"info/exclude", b"info/attributes"]).filter(|_| now.of.is_none()) {
            let path = Path::new(&join(git, name));
            if self.records.row(&path)?.seen.is_some() || ref_item(name) {
                self.pending.insert(path);
            }
        }
        self.pending.extend(self.records.below(&join(git, b"refs"))?);
        (repo.now, repo.bytes, repo.raw) = (now, bytes, raw);
        self.denied.remove(&Path::new(git));
        Ok(None)
    }
    /// Reads a file. `Some(None)`: it changes all the time.
    fn known(&mut self, path: &[u8]) -> Result<Option<Option<Known>>> {
        let Some((sig, body, whole)) = self.steady(&At::Live(Path::new(path)))? else { return Ok(None) };
        let Some(sig) = sig.filter(|_| whole) else { return Ok(Some(None)) };
        let ids = match body.bytes() {
            Some(bytes) => {
                let id = Oid::of("blob", bytes);
                [id, if bytes.contains(&b'\r') { Oid::of("blob", &unix_lines(bytes)) } else { id }]
            }
            None => {
                let Some(file) = self.root.read(path)? else { return Ok(Some(None)) };
                let ids = blobs(sig.size, |at| Ok(file.part(at, 1 << 20)?))?;
                if file.sig()? != sig {
                    return Ok(Some(None));
                }
                ids
            }
        };
        Ok(Some(Some(Known { sig: (sig.size, sig.modified, sig.changed, sig.file), kind: body.kind(), hash: body.hash(), len: body.len(), ids })))
    }
    /// All files in this folder, without those of repositories in it.
    fn walk(&mut self, top: &[u8]) -> Result<BTreeSet<Vec<u8>>> {
        let inner: Vec<Vec<u8>> = self.repos.keys().chain(&self.apart).filter(|d| d.len() > top.len() && below(top, d)).cloned().collect();
        let found = self.root.list(top, |dir| inner.iter().any(|d| d == dir))?;
        let cut = if top.is_empty() { 0 } else { top.len() + 1 };
        Ok(found.into_iter().filter(|p| p.len() > cut).map(|p| p[cut..].to_vec()).collect())
    }
    /// Git's files that matter. `None`: git is writing just now.
    pub(crate) fn raw(&mut self, dir: &[u8]) -> Result<Option<Raw>> {
        let tree = self.links.contains_key(dir);
        let mut names: Vec<Vec<u8>> = ["HEAD", "index", "packed-refs", "config", "shallow", "info/exclude", "info/attributes", "logs/refs/stash", "objects/info/alternates"].iter().chain(GOING_ON).map(|n| n.as_bytes().to_vec()).collect();
        for lock in ["index.lock", "HEAD.lock", "packed-refs.lock"] {
            let lock = self.git_path(dir, lock.as_bytes());
            if self.root.stat(&lock)?.is_some() && !self.left_over(&lock)? {
                return Ok(None);
            }
        }
        // The branches of a worktree are looked at with the main folder, except for the one that is open.
        for top in GOING_ON_DIRS.iter().chain(&["refs", "worktrees"][..if tree { 0 } else { 2 }]) {
            let at = self.git_path(dir, top.as_bytes());
            for path in self.root.list_all(&at, |d| d.ends_with(b"/refs/remotes") || d.ends_with(b"/refs/syncia") || *top == "worktrees" && d.ends_with(b"/logs"), |_| false)? {
                let name = [top.as_bytes(), &path[at.len()..]].concat();
                if path.ends_with(b".lock") {
                    self.left_over(&path)?;
                } else if *top == "refs" && !good_ref(&name) {
                    // One that is being written.
                } else if *top != "worktrees" || name.split(|&b| b == b'/').count() == 3 && (name.ends_with(b"/HEAD") || name.ends_with(b"/gitdir")) {
                    names.push(name)
                }
            }
        }
        // Its folder may have a name that is never listed.
        let head = self.root.read(&self.git_path(dir, b"HEAD"))?.map(|f| f.read()).transpose()?.unwrap_or_default();
        if let Some(branch) = head.trim_ascii().strip_prefix(b"ref: ") {
            if good_ref(branch) {
                names.push(branch.to_vec())
            }
        }
        let mut raw = Raw::default();
        for name in names {
            let path = self.git_path(dir, &name);
            let Some(sig) = self.root.stat(&path)? else { continue };
            if let Some((was, bytes)) = self.repos.get(dir).and_then(|r| r.read.get(&name)) {
                if *was == sig {
                    raw.files.insert(name, bytes.clone());
                    continue;
                }
            }
            let Some(file) = self.root.read(&path)? else { return Ok(None) };
            let bytes = file.read()?;
            // A branch that a power cut emptied, or that is a name for another one.
            if name.starts_with(b"refs/") && Oid::parse(bytes.trim_ascii()).is_none() && !bytes.starts_with(b"ref:") {
                return Err(busy(&format!("git's file {} is damaged", String::from_utf8_lossy(&name))));
            }
            if let (Some(sig), Some(repo)) = (self.settled(sig)?.filter(|s| file.sig().is_ok_and(|now| now == *s)), self.repos.get_mut(dir)) {
                repo.read.insert(name.clone(), (sig, bytes.clone()));
            }
            raw.files.insert(name, bytes);
        }
        if let Some(file) = self.root.read(&join(dir, b".gitattributes"))? {
            if file.read()?.windows(10).any(|w| w == b"filter=lfs") {
                raw.files.insert(b"LFS".to_vec(), vec![]);
            }
        }
        Ok(Some(raw))
    }
    /// A lock of ours. If nothing is put in place now, its folder was moved meanwhile, and git would wait for ever.
    fn left_over(&mut self, lock: &[u8]) -> Result<bool> {
        let mine = self.is_mine(lock)?;
        if mine && !self.locked && !self.options.read_only {
            self.root.remove(lock)?
        }
        Ok(mine)
    }
    pub(crate) fn objects(&mut self, dir: &[u8]) -> Result<Objects> {
        let git = join(self.main_of(dir), b".git");
        Objects::new(&mut self.root, &git)
    }
}
fn named(dir: &[u8], end: &str) -> Vec<u8> {
    format!("repos/{}{end}", &blake3::hash(dir).to_hex()[..32]).into_bytes()
}
/// Beside the synced folder: what is known about the files of this repository.
fn cache(dir: &[u8]) -> Vec<u8> {
    named(dir, ".files")
}
/// The content of a large item.
pub(crate) fn manifest(path: &[u8]) -> Vec<u8> {
    named(path, "")
}
/// Objects are being put into this repository, and until all are there, one may lack others that it names.
pub(crate) fn partial(dir: &[u8]) -> Vec<u8> {
    named(dir, ".partial")
}
/// It changes whenever the content does, and nothing else.
pub fn made_up(body: &Body) -> Seen {
    let hash = body.hash();
    let half = |i: usize| i64::from_be_bytes(hash.0[i..i + 8].try_into().unwrap());
    Seen { sig: Some(Sig { size: body.len(), modified: 0, changed: 0, file: half(0) as u64 ^ half(8) as u64 }), hash }
}
/// The same two names for a file that may be larger than the memory. `part`: what is there from this place on, nothing at the end.
fn blobs(size: u64, part: impl Fn(u64) -> Result<Vec<u8>>) -> Result<[Oid; 2]> {
    let start = |size: u64| { let mut sum = sha1_smol::Sha1::new(); sum.update(format!("blob {size}\0").as_bytes()); sum };
    // Once more without the `\r` of every line, whose number git wants to know first.
    let (mut sum, mut ends, mut at, mut last) = (start(size), 0, 0, 0);
    loop {
        let bytes = part(at)?;
        if bytes.is_empty() {
            break;
        }
        sum.update(&bytes);
        ends += (last == b'\r' && bytes[0] == b'\n') as u64 + bytes.windows(2).filter(|w| w == b"\r\n").count() as u64;
        (at, last) = (at + bytes.len() as u64, bytes[bytes.len() - 1])
    }
    let id = Oid(sum.digest().bytes());
    if ends == 0 {
        return Ok([id, id]);
    }
    let (mut sum, mut at, mut open) = (start(size.saturating_sub(ends)), 0, false);
    loop {
        let mut bytes = part(at)?;
        at += bytes.len() as u64;
        let end = bytes.is_empty();
        if open {
            bytes.insert(0, b'\r')
        }
        // The next part says whether this one ends a line.
        open = !end && bytes.last() == Some(&b'\r');
        if open {
            bytes.pop();
        }
        sum.update(&unix_lines(&bytes));
        if end {
            return Ok([id, Oid(sum.digest().bytes())]);
        }
    }
}
#[cfg(test)]
#[test]
fn names_of_large_files() {
    let text = b"a\r\nb\rc\n\r\r\n\r";
    let whole = [Oid::of("blob", text), Oid::of("blob", &unix_lines(text))];
    for n in 1..=text.len() {
        assert_eq!(blobs(text.len() as u64, |at| Ok(text[at as usize..].iter().copied().take(n).collect())).unwrap(), whole, "{n}")
    }
    assert_eq!(blobs(2, |at| Ok(b"ab"[at as usize..].to_vec())).unwrap(), [Oid::of("blob", b"ab"); 2])
}
fn unix_lines(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    for (i, b) in bytes.iter().enumerate() {
        if *b != b'\r' || bytes.get(i + 1) != Some(&b'\n') {
            out.push(*b)
        }
    }
    out
}
/// `path` is this folder, or in it.
pub fn below(dir: &[u8], path: &[u8]) -> bool {
    dir.is_empty() || path.strip_prefix(dir).is_some_and(|r| r.is_empty() || r[0] == b'/')
}
