//! A repository with a question: both laptops changed it. The other one's branch can be seen here as `aria/main`, so that a
//! person can merge it with git. Once ours has all that theirs has, there is nothing left to ask.
use super::{format::*, state::*};
use crate::{look::Saved, place::Place, Result};
use std::{collections::BTreeMap, fmt::Write};
use syncia_core::{Hash, Path, Row};

/// What to do about such a question.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Held {
    /// Objects of theirs are missing here.
    Fetch,
    /// Ours has all of theirs.
    Mine,
    /// A person decides.
    Ask,
}
const TIMES: u8 = 2;
/// Kept for as long as the question is there.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Note {
    theirs: Option<Oid>,
    /// Our branch.
    on: Vec<u8>,
    /// Our branch had that commit already when it came. If they went back to it on purpose, that must not be undone.
    had_it: bool,
    /// Where theirs is shown, and in which repository.
    shown: Vec<u8>,
    main: Vec<u8>,
    /// The branch that is open there: its path as an item.
    open: Vec<u8>,
    /// Our version and theirs, when ours was chosen for this. If the question came back, the other laptop had chosen its own.
    chosen: Option<(Hash, Hash)>,
    times: u8,
}
fn note(path: &Path) -> String {
    format!("held {}", String::from_utf8_lossy(path.bytes()))
}
/// Since a power cut: the commit that was open then.
fn cut(path: &Path) -> String {
    format!("cut {}", String::from_utf8_lossy(path.bytes()))
}
fn agreed(dir: &[u8]) -> String {
    format!("tip {}", String::from_utf8_lossy(dir))
}

impl Place {
    /// Questions about repositories, and the other laptop's version of each.
    pub fn held(&self) -> Result<Vec<(Path, Hash)>> {
        Ok(self.records.open_rows()?.into_iter().filter(|r| self.is_virtual(&r.0)).filter_map(|(path, row)| Some((path, row.card??))).collect())
    }
    /// The power went. What is not committed may be damaged, and must not win without a person who says so, or who commits it.
    pub(crate) fn note_cut(&mut self) -> Result<()> {
        for (path, _) in self.records.open_rows()? {
            if let Some((dir, Item::Checkout)) = item(path.bytes()) {
                let tip = self.repos.get(dir).and_then(|r| r.now.commit());
                self.records.set_meta(&cut(&path), tip.map_or(String::new(), |t| t.to_string()).as_bytes())?
            }
        }
        Ok(())
    }
    /// Questions about a branch that the other laptop only seems to have deleted: it is open there now, and so a part of the question about
    /// the repository.
    pub fn end_moot(&mut self) -> Result<()> {
        for (path, row) in self.records.open_rows()? {
            if !matches!(item(path.bytes()), Some((_, Item::Ref(_)))) || row.card != Some(None) || row.here().is_none() {
                continue;
            }
            let mut open = false;
            for name in self.records.metas("held ")? {
                let there: Option<Note> = self.records.meta(&name)?.and_then(|b| postcard::from_bytes(&b).ok());
                open = open || there.is_some_and(|n| n.open == path.bytes())
            }
            if open {
                self.records.put(&path, &Row { card: None, choice: None, ..row })?
            }
        }
        Ok(())
    }
    /// The content of an item, if it still is this version.
    pub fn state(&mut self, path: &Path, version: Hash) -> Result<Option<Vec<u8>>> {
        if !self.is_virtual(path) || self.covered(path.bytes()) {
            return Ok(None);
        }
        let now = match self.virtual_file(path.bytes()) {
            Err(e) if e.one_file => None,
            r => r?,
        };
        Ok(now.filter(|n| n.0.hash == version).and_then(|_| self.content(path.bytes())))
    }
    /// The other laptop's version of an item with a question.
    pub fn hold(&mut self, path: &Path, theirs: &[u8], peer: &str) -> Result<Held> {
        let (dir, what) = item(path.bytes()).unwrap();
        let (theirs, branch) = match &what {
            Item::Checkout => match Checkout::read(theirs) {
                Some(c) => { let branch = c.branch().map(|b| b.to_vec()); (c, branch) }
                None => return Ok(Held::Ask),
            },
            Item::Ref(name) if name.starts_with(b"refs/heads/") => (Checkout { head: b"ref: ".to_vec(), tip: Oid::parse(theirs.trim_ascii()), ..Checkout::default() }, Some(name.clone())),
            _ => return Ok(Held::Ask),
        };
        let known = self.records.meta(&note(path))?;
        let mut held: Note = known.as_deref().and_then(|b| postcard::from_bytes(b).ok()).unwrap_or_default();
        let its = theirs.of.clone().unwrap_or(dir.to_vec());
        let open = branch.as_ref().filter(|_| what == Item::Checkout).map(|b| join(&join(&its, b".git"), b)).unwrap_or_default();
        if held.open != open {
            held.open = open;
            self.records.set_meta(&note(path), &postcard::to_stdvec(&held)?)?
        }
        if !self.repos.get(dir).is_some_and(|r| r.trouble.is_none() && r.seen.is_some()) {
            return Ok(Held::Ask);
        }
        let ours = self.repos[dir].now.clone();
        let raw = self.repos[dir].raw.clone();
        let refs = self.refs_of(dir);
        let Some(tip) = theirs.commit() else { return Ok(Held::Ask) };
        let objects = self.objects(dir)?;
        if self.side.stat(&partial(self.main_of(dir)))?.is_some() || !objects.has(&mut self.root, &tip)? {
            // There it is a worktree of another repository, and ours does not have that commit on the other laptop either.
            return Ok(if its == self.main_of(dir) { Held::Fetch } else { Held::Ask });
        }
        let (mine, on) = match &what {
            Item::Ref(name) => (refs.get(name).copied(), name.clone()),
            _ => (ours.commit(), ours.branch().unwrap_or_default().to_vec()),
        };
        // They may have merged it into this branch and opened another one since.
        let same = branch.as_ref().and_then(|b| refs.get(b).copied());
        let mut has_theirs = false;
        for ours in mine.into_iter().chain(same) {
            has_theirs = has_theirs || self.has_commit(&objects, ours, tip)?
        }
        if held.theirs != Some(tip) {
            (held.theirs, held.on, held.had_it) = (Some(tip), on.clone(), has_theirs)
        }
        // Another branch that is open now says nothing about that.
        held.had_it &= has_theirs || held.on != on;

        // `aria/main`, also for the branch that is open here.
        let config = String::from_utf8_lossy(raw.get(b"config").unwrap_or_default()).into_owned();
        let names = (0..).map(|n| match n { 0 => peer.to_string(), 1 => format!("{peer}-syncia"), n => format!("{peer}-syncia-{n}") });
        let peer = names.into_iter().find(|n| !config.contains(&format!("[remote \"{n}\"]"))).unwrap();
        let short = branch.as_deref().and_then(|b| b.strip_prefix(b"refs/heads/")).map_or_else(|| self.links.get(dir).map_or(b"HEAD".to_vec(), |l| [b"HEAD-", &l.name[..]].concat()), |b| b.to_vec());
        let shown = [format!("refs/remotes/{peer}/").as_bytes(), &short[..]].concat();
        if !self.options.read_only && good_ref(&shown) {
            let main = self.main_of(dir).to_vec();
            if !held.shown.is_empty() && (&held.shown, &held.main) != (&shown, &main) {
                self.unshow(&held.main.clone(), &held.shown.clone())?;
            }
            let (at, text) = (self.git_path(dir, &shown), format!("{tip}\n"));
            if self.root.read(&at)?.map(|f| f.read()).transpose()?.as_deref() != Some(text.as_bytes()) {
                self.show(&at, text.as_bytes()).or_else(|e| if e.one_file { Ok(()) } else { Err(e) })?
            }
            (held.shown, held.main) = (shown, main)
        }
        let new = postcard::to_stdvec(&held)?;
        if known.as_ref() != Some(&new) {
            self.records.set_meta(&note(path), &new)?
        }

        // Neither had told the other of this branch as long as it was open.
        let fresh = matches!(what, Item::Ref(_)) && self.records.row(path)?.agreed.flatten().is_none();
        if let (true, Some(last)) = (fresh, self.agreed_tip(dir, &[b"ref: ", &on[..]].concat())?) {
            if tip == last {
                return Ok(Held::Mine); // only ours went on, or back
            }
            if mine == Some(last) {
                return Ok(Held::Ask);
            }
        }
        if !has_theirs {
            return Ok(Held::Ask);
        }
        if what != Item::Checkout {
            return Ok(if held.had_it && !fresh { Held::Ask } else { Held::Mine });
        }
        if let (Some(then), Some(mine)) = (self.records.meta(&cut(path))?, mine) {
            if then == mine.to_string().as_bytes() {
                return Ok(Held::Ask);
            }
        }
        if held.had_it {
            let went_on = match self.agreed_tip(dir, &ours.head)? {
                // Without a new commit of theirs there is another reason to ask, for example a power cut here.
                Some(last) if ours.head == theirs.head && tip != last => self.has_commit(&objects, tip, last)?,
                _ => false,
            };
            if !went_on {
                return Ok(Held::Ask);
            }
        }
        // All that they have not committed is the same here.
        let calm = ours.going_on.is_empty() && theirs.going_on.is_empty() && !ours.index.iter().flatten().any(|e| e.stage > 0);
        let Some(committed) = objects.files_of(&mut self.root, &tip)? else { return Ok(Held::Ask) };
        let entry = |c: &Checkout, path: &[u8]| c.index.iter().flatten().find(|e| e.path == path).map(|e| (e.mode, e.id));
        let same = theirs.files.iter().filter(|f| f.changed).all(|f| ours.files.binary_search_by(|o| o.path.cmp(&f.path)).is_ok_and(|i| ours.files[i].hash == f.hash));
        let staged = theirs.index.iter().flatten().filter(|e| committed.get(&e.path) != Some(&(e.mode, e.id))).all(|e| entry(&ours, &e.path) == Some((e.mode, e.id)));
        let theirs_has: std::collections::HashSet<&[u8]> = theirs.files.iter().map(|f| &f.path[..]).collect();
        let entries: std::collections::HashSet<&[u8]> = theirs.index.iter().flatten().map(|e| &e.path[..]).collect();
        let gone = committed.keys().filter(|p| !theirs_has.contains(&p[..]) || !entries.contains(&p[..])).all(|p| ours.files.binary_search_by(|o| o.path.cmp(p)).is_err());
        Ok(if calm && same && staged && gone { Held::Mine } else { Held::Ask })
    }
    fn has_commit(&mut self, objects: &super::objects::Objects, new: Oid, old: Oid) -> Result<bool> {
        if let Some(known) = self.contained.get(&(new, old)) {
            return Ok(*known);
        }
        let has = objects.contains(&mut self.root, &new, &old)?;
        self.contained.insert((new, old), has);
        Ok(has)
    }
    /// `false`: ours was chosen before, and that did not end the question. A person decides. Once more is fine: a choice made just before the
    /// other laptop hears of our version does not count.
    pub fn choose_once(&mut self, path: &Path, there: Hash) -> Result<bool> {
        let Some(here) = self.records.row(path)?.here() else { return Ok(false) };
        let mut held: Note = self.records.meta(&note(path))?.and_then(|b| postcard::from_bytes(&b).ok()).unwrap_or_default();
        held.times = if held.chosen == Some((here, there)) { held.times + 1 } else { 1 };
        if held.times > TIMES {
            return Ok(false);
        }
        held.chosen = Some((here, there));
        self.records.set_meta(&note(path), &postcard::to_stdvec(&held)?)?;
        Ok(true)
    }
    /// The questions that are over leave nothing behind.
    pub fn release(&mut self) -> Result<()> {
        for name in self.records.metas("cut ")? {
            if !self.records.row(&Path::new(&name.as_bytes()[4..]))?.open() {
                self.records.forget_meta(&name)?
            }
        }
        for name in self.records.metas("held ")? {
            let path = Path::new(&name.as_bytes()[5..]);
            if self.records.row(&path)?.card.is_some() {
                continue;
            }
            let held: Option<Note> = self.records.meta(&name)?.and_then(|b| postcard::from_bytes(&b).ok());
            if let (Some(held), false) = (held, self.options.read_only) {
                if good_ref(&held.shown) {
                    match self.unshow(&held.main, &held.shown) {
                        Err(e) if !e.one_file => return Err(e),
                        Ok(false) => continue, // at the next time
                        _ => {}
                    }
                }
            }
            self.records.forget_meta(&name)?
        }
        Ok(())
    }
    /// The commit of this branch when both had it open and agreed.
    pub(super) fn agreed_tip(&self, dir: &[u8], head: &[u8]) -> Result<Option<Oid>> {
        Ok(self.records.meta(&agreed(self.main_of(dir)))?.and_then(|b| postcard::from_bytes::<BTreeMap<Vec<u8>, Oid>>(&b).ok()).and_then(|all| all.get(head).copied()))
    }
    /// Both have this checkout: which commit was open when they agreed last?
    pub(crate) fn note_agreed(&self, path: &Path, row: &Row) -> Result<()> {
        let Some((dir, Item::Checkout)) = item(path.bytes()) else { return Ok(()) };
        let Some(repo) = self.repos.get(dir) else { return Ok(()) };
        // After an answer for the other laptop's version, ours only counts as agreed so that theirs can come.
        let answered = self.records.row(path)?.card.is_some();
        if !answered && row.here().is_some() && row.agreed == Some(row.here()) && repo.seen.map(|s| s.hash) == row.here() {
            let main = self.main_of(dir);
            let known = self.records.meta(&agreed(main))?;
            let mut all: BTreeMap<Vec<u8>, Oid> = known.as_deref().and_then(|b| postcard::from_bytes(b).ok()).unwrap_or_default();
            // Of branches that are gone nobody asks.
            let refs = self.refs_of(dir);
            all.retain(|head, _| head.strip_prefix(b"ref: ").is_some_and(|b| refs.contains_key(b)));
            all.extend(repo.now.commit().map(|tip| (repo.now.head.clone(), tip)));
            let new = postcard::to_stdvec(&all)?;
            self.mixed.set(true);
            if known != Some(new.clone()) {
                self.records.set_meta(&agreed(main), &new)?
            }
        }
        Ok(())
    }

    /// For a person: what is in this version of a repository.
    pub(crate) fn describe(&mut self, path: &Path, version: Hash) -> Result<Option<Saved>> {
        let Some(bytes) = self.state(path, version)? else { return Ok(None) };
        let (dir, what) = item(path.bytes()).unwrap();
        let objects = self.objects(dir)?;
        let mut out = String::new();
        let commits = |place: &mut Place, from: Option<Oid>, out: &mut String| -> Result<()> {
            let mut next = from;
            for _ in 0..30 {
                let Some(id) = next else { break };
                let Some(c) = objects.commit(&mut place.root, &id)? else { break };
                let _ = writeln!(out, "{} {}", &id.to_string()[..7], c.subject);
                next = c.parents.first().copied()
            }
            Ok(())
        };
        match &what {
            Item::Checkout => {
                let Some(c) = Checkout::read(&bytes) else { return Ok(None) };
                let _ = match c.branch() {
                    Some(b) => writeln!(out, "Branch {}", String::from_utf8_lossy(b.strip_prefix(b"refs/heads/").unwrap_or(b))),
                    None => writeln!(out, "No branch"),
                };
                if !c.going_on.is_empty() {
                    let _ = writeln!(out, "In the middle of a merge or a rebase");
                }
                let changed: Vec<&Covered> = c.files.iter().filter(|f| f.changed).collect();
                if !changed.is_empty() {
                    let _ = writeln!(out, "\nNot committed:");
                    for f in changed.iter().take(200) {
                        // What is in it is part of the version, or two that differ would look the same.
                        let _ = writeln!(out, "{} ({} bytes, {})", String::from_utf8_lossy(&f.path), f.len, &blake3::Hash::from(f.hash.0).to_hex()[..6]);
                    }
                }
                let _ = writeln!(out, "\nCommits:");
                commits(self, c.commit(), &mut out)?
            }
            Item::Ref(name) if name != b"refs/stash" => commits(self, Oid::parse(bytes.trim_ascii()), &mut out)?,
            Item::Ref(_) => out = bytes.split(|&b| b == b'\n').filter_map(|l| l.split(|&b| b == b'\t').nth(1)).fold(out, |out, l| out + &String::from_utf8_lossy(l) + "\n"),
            _ => out = String::from_utf8_lossy(&bytes).into(),
        }
        let repo = &self.repos[dir];
        let newest = repo.files().map(|f| f.1.modified).chain(repo.sigs().map(|f| f.1.modified)).max().unwrap_or(0);
        Ok(Some(Saved { time: crate::look::seconds(newest), size: out.len() as u64, bytes: Some(out.into_bytes()) }))
    }
}
