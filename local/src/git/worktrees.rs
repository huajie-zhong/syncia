//! Worktrees: other folders that belong to the same repository. Each is a checkout of its own, `W/.git`. Its branches, objects and settings
//! are those of the main folder, and git's own files about it are in `main/.git/worktrees/<name>`. The paths in there are written anew on
//! each laptop.
use super::{format::*, state::*};
use crate::{os::fs, place::Place, Result, WINDOWS};
use std::collections::BTreeMap;

/// What a worktree belongs to.
#[derive(Clone, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Link {
    /// The main folder of the repository.
    pub main: Vec<u8>,
    /// The name that git gave it on this laptop.
    pub name: Vec<u8>,
}
impl Link {
    /// Where git keeps what is only its own.
    pub fn own(&self) -> Vec<u8> {
        join(&self.main, &[b".git/worktrees/", &self.name[..]].concat())
    }
}
/// Another checkout of the same repository, as its main folder names it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Tree {
    /// `None`: it is not synced.
    pub dir: Option<Vec<u8>>,
    pub branch: Option<Vec<u8>>,
    /// For a person.
    pub at: String,
}
/// All checkouts have this one in common.
fn shared(name: &[u8]) -> bool {
    ![&b"refs/bisect"[..], b"refs/rewritten"].iter().any(|s| below(s, name)) && [&b"refs/"[..], b"info/", b"objects/", b"logs/refs/", b"packed-refs", b"config", b"shallow", b"worktrees/"].iter().any(|s| name.starts_with(s))
}
pub(crate) enum Dot {
    /// The main folder of a repository.
    Main,
    Worktree(Link),
    /// One whose links lead nowhere. It is not gone.
    Broken,
    /// A submodule, or a worktree of something that is not synced.
    Other,
    Nothing,
}
pub(crate) const BROKEN: &str = "git does not find it any more. In the main folder of the repository run: git worktree repair, with the path of this folder";

pub(crate) const UNFINISHED: &str = "git has not finished making this worktree";

impl Place {
    /// Those that git could not work with are looked at again, also if nothing was heard of them.
    pub(crate) fn mark_broken(&mut self) -> Result<()> {
        for dir in self.apart.clone() {
            self.all |= match self.dot(&dir) {
                Err(e) if !e.one_file => return Err(e),
                r => !matches!(r, Ok(Dot::Other) | Err(_)),
            }
        }
        for (dir, repo) in self.repos.iter_mut().filter(|r| r.1.trouble.as_deref().is_some_and(|t| t == BROKEN || t == UNFINISHED)) {
            repo.stale = true;
            self.pending.insert(syncia_core::Path::new(&join(dir, b".git")));
        }
        Ok(())
    }
    pub(crate) fn main_of<'a>(&'a self, dir: &'a [u8]) -> &'a [u8] {
        self.links.get(dir).map_or(dir, |l| &l.main)
    }
    /// Where one of git's files for this checkout is.
    pub(crate) fn git_path(&self, dir: &[u8], name: &[u8]) -> Vec<u8> {
        match self.links.get(dir) {
            Some(link) if shared(name) => join(&join(&link.main, b".git"), name),
            Some(link) => join(&link.own(), name),
            None => join(&join(dir, b".git"), name),
        }
    }
    /// All branches of its repository, as they were at the last look.
    pub(crate) fn refs_of(&self, dir: &[u8]) -> BTreeMap<Vec<u8>, Oid> {
        self.repos.get(self.main_of(dir)).map(|r| r.raw.refs()).unwrap_or_default()
    }
    /// The checkout that has this branch open here.
    pub(crate) fn holder(&self, main: &[u8], branch: &[u8]) -> Option<Vec<u8>> {
        let repo = self.repos.get(main)?;
        if repo.now.branch() == Some(branch) {
            return Some(main.to_vec());
        }
        repo.trees.iter().find(|t| t.branch.as_deref() == Some(branch)).and_then(|t| t.dir.clone())
    }

    /// The synced folder as git writes it.
    fn top(&self) -> Vec<u8> {
        let at = self.at.as_os_str().as_encoded_bytes();
        if !WINDOWS {
            return at.strip_suffix(b"/").unwrap_or(at).to_vec();
        }
        let at: Vec<u8> = at.iter().map(|&b| if b == b'\\' { b'/' } else { b }).collect();
        at.strip_prefix(b"//?/").unwrap_or(&at).trim_ascii_end().strip_suffix(b"/").map_or_else(|| at.strip_prefix(b"//?/").unwrap_or(&at).to_vec(), |a| a.to_vec())
    }
    pub(crate) fn absolute(&self, path: &[u8]) -> Vec<u8> {
        join(&self.top(), path)
    }
    /// A path in one of git's files, from the synced folder on. `from`: the folder that it starts from, unless it is a whole one.
    pub(super) fn inside(&self, from: &[u8], text: &[u8]) -> Option<Vec<u8>> {
        let text: Vec<u8> = text.trim_ascii().iter().map(|&b| if WINDOWS && b == b'\\' { b'/' } else { b }).collect();
        let whole = text.starts_with(b"/") || WINDOWS && text.get(1) == Some(&b':');
        let full = if whole { text } else { join(&self.absolute(from), &text) };
        let mut parts: Vec<&[u8]> = vec![];
        for part in full.split(|&b| b == b'/') {
            match part {
                b"" | b"." => {}
                b".." => drop(parts.pop()?),
                _ => parts.push(part),
            }
        }
        let top = self.top();
        let top: Vec<&[u8]> = top.split(|&b| b == b'/').filter(|p| !p.is_empty()).collect();
        let same = |a: &[u8], b: &[u8]| a == b || WINDOWS && String::from_utf8_lossy(a).to_lowercase() == String::from_utf8_lossy(b).to_lowercase();
        (parts.len() >= top.len() && parts.iter().zip(&top).all(|(a, b)| same(a, b))).then(|| parts[top.len()..].join(&b"/"[..]))
    }
    /// What `dir/.git` is.
    pub(crate) fn dot(&mut self, dir: &[u8]) -> Result<Dot> {
        let git = join(dir, b".git");
        if self.root.is_folder(&git)? {
            return Ok(if self.root.stat(&join(&git, b"HEAD"))?.is_some() { Dot::Main } else { Dot::Nothing });
        }
        let Some(text) = self.root.read(&git)?.map(|f| f.read()).transpose()? else { return Ok(Dot::Nothing) };
        let Some(to) = text.strip_prefix(b"gitdir:").and_then(|t| self.inside(dir, t)) else { return Ok(Dot::Other) };
        let parts: Vec<&[u8]> = to.split(|&b| b == b'/').collect();
        let [main @ .., b".git", b"worktrees", name] = &parts[..] else { return Ok(Dot::Other) };
        let link = Link { main: main.join(&b"/"[..]), name: name.to_vec() };
        if !self.lists(&link.main) {
            return Ok(Dot::Other);
        }
        if self.root.stat(&join(&link.own(), b"HEAD"))?.is_none() {
            return Ok(Dot::Broken);
        }
        let back = self.root.read(&join(&link.own(), b"gitdir"))?.map(|f| f.read()).transpose()?.unwrap_or_default();
        Ok(if self.inside(&link.own(), &back).as_deref() == Some(&git) { Dot::Worktree(link) } else { Dot::Broken })
    }
    /// The worktrees that this repository knows, if their folders are there.
    pub(crate) fn trees(&mut self, main: &[u8], raw: &Raw) -> Result<Vec<Tree>> {
        let mut out = vec![];
        for (name, text) in raw.files.iter().filter(|f| f.0.starts_with(b"worktrees/") && f.0.ends_with(b"/gitdir")) {
            let own = &name[..name.len() - 7];
            let Some(head) = raw.get(&[own, b"/HEAD"].concat()) else { continue };
            let branch = head.trim_ascii().strip_prefix(b"ref: ").map(|b| b.to_vec());
            let at = String::from_utf8_lossy(text).trim().trim_end_matches(".git").trim_end_matches(['/', '\\']).to_string();
            let path = self.inside(&join(&join(main, b".git"), own), text);
            let there = match &path {
                // Another one may have come to its place.
                Some(path) => match path.strip_suffix(b".git").and_then(|d| d.strip_suffix(b"/")) {
                    Some(dir) => matches!(self.dot(dir)?, Dot::Worktree(l) if l.main == main && own.strip_prefix(b"worktrees/") == Some(&l.name)),
                    None => false,
                },
                // A disk that is not there now is not a worktree that is gone.
                None => {
                    let is = |at: &str| fs::symlink_metadata(std::path::Path::new(at)).is_ok();
                    let away = if WINDOWS { at.get(1..2) != Some(":") || !at.get(..3).is_some_and(is) } else { at.starts_with("/media/") || at.starts_with("/mnt/") || at.starts_with("/run/media/") };
                    is(&at) || away
                }
            };
            if there {
                let dir = path.and_then(|p| Some(p.strip_suffix(b".git")?.strip_suffix(b"/")?.to_vec())).filter(|d| self.lists(d));
                out.push(Tree { dir, branch, at })
            }
        }
        Ok(out)
    }
    /// Files in this folder are synced, as far as names say.
    fn lists(&self, dir: &[u8]) -> bool {
        let file = join(dir, b"x");
        !crate::ignore::ignored_path(&file) && !self.rules_hide(&file)
    }
    /// Another checkout here has this branch open. Then it is never moved: the next commit there would undo what came.
    pub(crate) fn elsewhere(&self, main: &[u8], dir: &[u8], branch: &[u8]) -> Option<String> {
        let repo = self.repos.get(main)?;
        let tree = repo.trees.iter().find(|t| t.branch.as_deref() == Some(branch) && t.dir.as_deref() != Some(dir));
        let at = tree.map(|t| t.at.clone()).or_else(|| (dir != main && repo.now.branch() == Some(branch)).then(|| String::from_utf8_lossy(main).into_owned()))?;
        Some(format!("the branch {} is open in {at} on this laptop, and somewhere else on the other one. Open another branch in one of the two", String::from_utf8_lossy(branch.strip_prefix(b"refs/heads/").unwrap_or(branch))))
    }
    /// Something in `main/.git` changed: which worktrees have to be looked at again?
    pub(crate) fn mark_trees(&mut self, main: &[u8], name: &[u8]) {
        let own = name.strip_prefix(b"worktrees/").map(|r| r.split(|&b| b == b'/').next().unwrap_or_default().to_vec());
        let mut marked = vec![];
        for (dir, link) in self.links.iter().filter(|l| l.1.main == main) {
            let Some(repo) = self.repos.get_mut(dir) else { continue };
            let concerns = match &own {
                Some(own) => *own == link.name || own.is_empty(),
                None => repo.now.branch() == Some(name) || shared(name) && !ref_item(name) || name.is_empty() || b"refs/heads".starts_with(name),
            };
            if concerns {
                repo.stale = true;
                marked.push(syncia_core::Path::new(&join(dir, b".git")))
            }
        }
        // It may have been repaired.
        for (dir, repo) in self.repos.iter_mut().filter(|r| own.is_some() && r.1.trouble.is_some()) {
            repo.stale = true;
            marked.push(syncia_core::Path::new(&join(dir, b".git")))
        }
        self.pending.extend(marked)
    }
}
