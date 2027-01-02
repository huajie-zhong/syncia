//! What must be true, whatever happened. Every save has a text of its own, so that each version can be found again.
use std::collections::{BTreeMap, BTreeSet};

pub type Files = BTreeMap<String, String>;
#[derive(Clone, Debug)]
pub struct Version {
    pub path: String,
    /// `None`: the person deleted the file.
    pub text: Option<String>,
    pub by: usize,
    /// The person made another one while looking at this one.
    over: bool,
    /// The power went before it was on disk, and no other laptop had it.
    gone: bool,
    /// The commit that the person gave up, when they went back to an earlier one.
    from: Option<String>,
}
/// The person's list of what is not synced: a comment, and one line.
pub const LIST: &str = ".synciaignore";
pub fn hides(line: &str, path: &str) -> bool { match line.strip_prefix('/') { Some(dir) => path.strip_prefix(dir).is_some_and(|r| r.starts_with('/')), None => !line.is_empty() && path.split('/').any(|n| n == line) } }
#[derive(Default)]
pub struct Judge {
    /// Every line that was in the list once. What it hid counts as new on both laptops afterwards.
    pub lists: Vec<&'static str>,
    pub all: Vec<Version>,
    /// Versions that no power cut may take: from each laptop, and from both together.
    safe: [BTreeSet<usize>; 3],
    broken: Option<String>,
    /// Versions that a power cut on this laptop seems to have taken, until it is repaired.
    sought: [Vec<usize>; 2],
    /// What people replaced on this laptop itself: nobody promised to keep that.
    own_over: [BTreeSet<usize>; 2],
    /// The power went, and Syncia has not repaired it yet: a person who saves now may do that on top of damage.
    pub down: [bool; 2],
    /// It went at least once.
    pub went: [bool; 2],
    /// Saved by a person just before Syncia ended there, so nobody flushed it. If it is damaged by a power cut, what came later may not find its place.
    unflushed: [BTreeSet<String>; 2],
    windows: bool,
    /// Syncia put these into an empty folder that stood in for the right one for a moment. It notices that they are not there within a day.
    pub adrift: BTreeSet<String>,
    /// Its disk is full.
    pub full: [bool; 2],
    /// It is full right now.
    pub tight: [bool; 2],
    /// Syncia is open on this laptop, or ended without a word, so its records tell of a power cut. It cannot know of one while
    /// it does not run. `new`: what one damaged before that, or while Syncia could not read it.
    pub opened: [bool; 2],
    pub new: BTreeSet<String>,
    /// Branches that a person deleted.
    pub deleted: BTreeSet<String>,
    /// There was a question, and with an answer a branch may leave the sight of a person.
    pub questions: bool,
    /// What cuts left of files on each laptop. If that is the same on both, there is nothing to choose from.
    ruins: [BTreeSet<(String, String)>; 2],
    /// The same, where the records of that were deleted since.
    forgotten: BTreeSet<(String, String)>,
    /// Paths where it is not clear what the person saw, for example in the moment when Syncia replaced the file. Nothing
    /// may be lost there, but Syncia may ask.
    /** Were arriving on a laptop when Syncia failed there. If another file of the batch is in use, nobody knows later whose these are. */ arriving: BTreeSet<String>,
    pub vague: BTreeSet<String>,
    /// Which versions each laptop showed while all was quiet, and which the person replaced there.
    shown: [BTreeSet<usize>; 2],
    replaced: [BTreeSet<usize>; 2],
    /// After a power cut Syncia may ask once more than needed. Also if a line leaves the list while a change still waits,
    /// for example for a large file: then everything is compared, and that cannot tell a change from an old version.
    pub cut: bool,
    /// So many versions there were when it was quiet the last time.
    old: usize,
    /// Files with the same content that may be run now, or the like, since then: that arrives as a change too.
    pub kinds: [BTreeSet<String>; 2],
    /// Syncia did not run here, or could not. What a person does then comes before it knows what it had put in place.
    pub unsure: [bool; 2],
    /// Something cannot be read. If Syncia is also interrupted then, it may ask.
    pub shut: bool,
    /// Syncia's own folder was deleted once, and with it an answer that was given but not carried out.
    pub wiped: bool,
    /// It was deleted while Syncia ran, and that one still runs.
    pub bare: [bool; 2],
}
impl Judge {
    pub fn new(windows: bool) -> Self { Judge { windows, ..Default::default() } }
    fn find(&self, path: &str, text: &str) -> Option<usize> { self.all.iter().rposition(|v| v.path == path && v.text.as_deref() == Some(text)) }
    /// A person on laptop `l` saves, or deletes, where they see `saw`.
    pub fn act(&mut self, l: usize, path: &str, saw: Option<&str>, text: Option<&str>) {
        if crate::git::covered(path) {
            // Perhaps an ordinary file by now: the repository was deleted on the other laptop.
            if let Some(saw) = saw { for (i, v) in self.all.iter_mut().enumerate() { if (v.by == l || self.shown[l].contains(&i)) && crate::git::in_tree(&v.path) == crate::git::in_tree(path) && v.text.as_ref().is_some_and(|t| crate::git::with_file(t, saw)) { v.over |= v.by == l; self.replaced[l].insert(i); if crate::git::moving(l) { self.vague.insert(v.path.clone()); } } } }
            return
        }
        if self.unsure[l] { self.vague.insert(path.into()); }
        if self.full[1 - l] { self.vague.insert(path.into()); } // half of a batch may be in place there, not noted, and this comes on top
        // The power went on the other laptop while its newest save arrived here, and that one gives way to this. Nobody has it then.
        if self.down[1 - l] { for (i, v) in self.all.iter_mut().enumerate() { if v.path == path && v.by != l && v.text.is_some() && !self.shown[l].contains(&i) { v.gone = true; self.sought[1 - l].retain(|&x| x != i) } } }
        for (i, v) in self.all.iter().enumerate() { if v.path == path && v.text.is_some() && (self.down[l] || v.text.as_deref() == saw) { self.own_over[l].insert(i); } }
        // What a person deletes in a repository may have been a part of earlier states too.
        if path.contains("/.git") { for (i, v) in self.all.iter().enumerate() { if v.path == path { self.replaced[l].insert(i); self.own_over[l].insert(i); } } }
        if text.is_none() { self.deleted.insert(path.into()); }
        // Nobody can go back to a state whose branch they deleted here themselves.
        if let (Some(commit), None, true) = (saw, text, path.contains("/.git/refs/heads/")) { for (i, v) in self.all.iter().enumerate() { if v.text.as_ref().is_some_and(|t| crate::git::needs(t, commit)) { self.replaced[l].insert(i); self.own_over[l].insert(i); } } }
        // Both did the same in their repositories. If one of them then does more, that looks like two changes.
        if path.contains("/.git") && text.is_some() && self.all.iter().enumerate().any(|(i, v)| v.path == path && v.text.as_deref() == text && v.by != l && !self.shown[l].contains(&i)) { self.vague.insert(path.into()); }
        // All of these is in what they saw.
        if let Some(old) = saw.filter(|_| path.ends_with("/.git")) { for (i, v) in self.all.iter_mut().enumerate() { if (v.by == l || self.shown[l].contains(&i)) && v.path == path && v.text.as_ref().is_some_and(|t| crate::git::passed(t, old)) { v.over = true } } }
        match saw {
            Some(old) => match self.find(path, old) { Some(v) => { for i in 0..self.all.len() { if self.all[i].path == path && self.all[i].text == self.all[v].text { self.all[i].over = true; self.replaced[l].insert(i); } } } None => { self.vague.insert(path.into()); } },
            None => {
                if self.all.iter().enumerate().any(|(i, v)| v.path == path && !v.over && v.text.is_some() && (v.by == l || self.shown[l].contains(&i))) { self.vague.insert(path.into()); }
                if self.all[self.old..].iter().any(|v| v.path == path && v.text.is_none() && v.by != l) { self.vague.insert(path.into()); } // both at the same time
                if (0..2).all(|by| self.all.iter().any(|v| v.path == path && v.text.is_none() && !v.over && v.by == by)) { self.vague.insert(path.into()); } // each deleted it, without knowing of the other
                for v in &mut self.all { if v.path == path && v.text.is_none() { v.over = true } }
            }
        }
        if let (Some(t), Some(old)) = (text, self.all.iter().find(|v| v.path == path && v.text.as_deref() == text)) { if saw != Some(t) && old.over { self.vague.insert(path.into()); } } // an older version came back
        self.cut |= self.down[l]; // Syncia starts after a power cut, and cannot know that this came later
        self.all.push(Version { path: path.into(), text: text.map(String::from), by: l, over: false, gone: false, from: saw.filter(|s| path.contains("/.git/refs/heads/") && text.is_some_and(|t| crate::git::after(s, t))).map(String::from) })
    }
    /// A person deleted this repository, and with it branches that were still on their way.
    pub fn end(&mut self, l: usize, repo: &str) { for (i, v) in self.all.iter_mut().enumerate() { if v.path.strip_prefix(repo).is_some_and(|p| p.starts_with('/')) { self.replaced[l].insert(i); v.over = true; self.vague.insert(v.path.clone()); } } }
    /// A person merged this commit of the other laptop.
    pub fn join(&mut self, l: usize, (commit, branch): &(String, String), tree: bool) { for v in &mut self.all { if v.by != l && v.text.as_ref().is_some_and(|t| t == commit && v.path == *branch || crate::git::in_tree(&v.path) == tree && crate::git::has(t, commit)) { v.over = true } } }
    /// All is quiet, and laptop `l` shows this. If Syncia is not `done`, what comes next still meets what is on its way.
    pub fn quiet(&mut self, l: usize, files: &Files, done: bool) {
        // What nobody replaced or deleted is still there, also if it would come back later.
        for &i in &self.shown[l] { let v = &self.all[i]; if !v.over && !v.gone && !self.replaced[l].contains(&i) && !self.vague.contains(&v.path) && !self.cut && files.get(&v.path) != v.text.as_ref() && !matches!((&v.text, files.get(&v.path)), (Some(a), Some(b)) if crate::git::within(a, b) || crate::git::mixed(b, self.all.iter().filter(|x| x.path == v.path).filter_map(|x| x.text.as_deref()))) && !(v.path.contains("/.git/refs/heads/") && files.iter().any(|(p, new)| p.contains("/.git/refs/heads/") && (new == v.text.as_ref().unwrap() || crate::git::after(new, v.text.as_ref().unwrap())))) && self.broken.is_none() {
            self.broken = Some(format!("VANISHED: {:?} of {} on laptop {l}, and nobody did that", v.text.as_ref().unwrap(), v.path))
        } }
        if done { self.old = self.all.len(); self.kinds = Default::default() } self.seen(l, files) }
    /// Laptop `l` shows this now.
    pub fn seen(&mut self, l: usize, files: &Files) { for (p, t) in files { if let Some(v) = self.find(p, t) { self.shown[l].insert(v); } } }
    /// Both laptops are done, and both say so. Each version that both have shown is safe now: at least on one of them, and what came from the
    /// other laptop also on this one.
    pub fn done(&mut self, left: [&BTreeSet<String>; 2]) {
        for (i, v) in self.all.iter().enumerate() {
            let Some(t) = &v.text else { continue };
            if self.shown.iter().all(|s| s.contains(&i)) && left.iter().any(|l| l.contains(t)) { self.safe[2].insert(i); }
            // Windows cannot flush a file that Syncia may not open, and writes it some seconds later by itself. The other laptop has it.
            // Nor can a Syncia whose own folder was deleted under it repair anything.
            for l in 0..2 { if !self.bare[l] && !self.shut && !self.unflushed[l].contains(&v.path) && !self.all.iter().any(|x| x.by == l && x.text == v.text) && self.shown[l].contains(&i) && left[l].contains(t) { self.safe[l].insert(i); } }
        }
    }
    /// After a power cut on `l`: its files before and after, every version that it has now, and what is left on both.
    pub fn power(&mut self, l: usize, before: &Files, after: &Files, own: &BTreeSet<String>, left: &BTreeSet<String>, calm: bool) {
        self.cut |= !calm; // otherwise only what the person's own programs saved here was not flushed
        // The power went on both in the same moment: nobody promised that together they still have the newest save.
        // Each one alone still keeps what it had received before (`safe[l]`).
        if self.down[1 - l] { for i in std::mem::take(&mut self.safe[2]) { let v = &mut self.all[i]; if !v.over { v.gone = true; self.vague.insert(v.path.clone()); } } }
        // The disk of the other one is full, and Syncia says so there: what arrived just before could not be made durable. That is the only copy now.
        if self.tight[1 - l] { let all = &self.all; self.safe[2].retain(|&i| all[i].text.as_ref().is_some_and(|t| own.contains(t))) }
        (self.down[l], self.went[l]) = (true, true);
        self.ruins[l].extend(after.iter().filter(|(p, t)| before.get(*p) != Some(t)).map(|(p, t)| (p.clone(), t.clone())));
        if !self.opened[l] { self.new.extend(before.keys().chain(after.keys()).filter(|p| before.get(*p) != after.get(*p)).cloned()) }
        let paths: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
        for p in paths { if before.get(p) != after.get(p) && (!calm || self.all.iter().any(|v| v.by == l && v.path == *p)) { self.vague.insert(p.clone()); } }
        for &i in &self.shown[l] { let v = &self.all[i]; if !own.contains(v.text.as_ref().unwrap()) || after.get(&v.path) != v.text.as_ref() { self.replaced[l].insert(i); } }
        for (i, v) in self.all.iter_mut().enumerate() {
            match &v.text {
                // It was moved or saved here, and that is undone. The other laptop never had it under this name.
                Some(t) if v.by == l && before.get(&v.path) == Some(t) && !after.contains_key(&v.path) && !self.shown[1 - l].contains(&i) => v.gone = true,
                Some(t) if !left.contains(t) => { if !v.gone { self.sought[l].push(i) } v.gone = true }
                Some(t) if v.by == l && before.get(&v.path) == Some(t) && after.get(&v.path) != Some(t) && !self.shown[1 - l].contains(&i) => v.gone = true,
                None if v.by == l && !v.over => {
                    self.vague.insert(v.path.clone());
                }
                _ => {}
            }
        }
    }
    /// Everything that Syncia knew on `l` is gone, and its history: it can only compare both laptops then.
    pub fn wipe(&mut self, l: usize, here: &Files, before: &BTreeSet<String>, own: &BTreeSet<String>, left: &BTreeSet<String>) {
        (self.cut, self.wiped, self.bare[l], self.opened[l]) = (true, true, true, false);
        // What arrived may not be flushed yet, and what would repair it is gone. The other laptop has it.
        let new = self.all.iter().filter(|v| v.by != l && v.text.is_some() && here.get(&v.path) == v.text.as_ref()).map(|v| v.path.clone());
        self.unflushed[l].extend(new);
        // Nor does it know any more which files the last cut damaged.
        for r in std::mem::take(&mut self.ruins[l]) { self.forgotten.insert(r); }
        self.safe[l].clear();
        // If it had the only copy that was flushed, the other laptop's own save is still as the program left it.
        let there = self.safe[1 - l].clone(); self.safe[2].retain(|&i| self.all[i].text.as_ref().is_some_and(|t| left.contains(t) && (own.contains(t) || there.contains(&i))));
        for (i, v) in self.all.iter_mut().enumerate() {
            self.vague.insert(v.path.clone()); // a file that was deleted may come back
            let Some(t) = &v.text else { continue };
            if !own.contains(t) || here.get(&v.path) != Some(t) { self.replaced[l].insert(i); }
            if before.contains(t) && !left.contains(t) { v.gone = true }
        }
    }
    /// What is in repositories on `l` may be in pieces there.
    pub fn apart(&mut self, l: usize) { for (i, v) in self.all.iter().enumerate() { if v.path.contains("/.git") { self.replaced[l].insert(i); } } }
    /// A person wants old versions deleted on `l`: these. `here`: which of them are then nowhere on `l`, and `all`: nor on the other laptop.
    pub fn delete(&mut self, l: usize, files: &Files, these: &BTreeSet<String>, here: &BTreeSet<String>, all: &BTreeSet<String>) {
        for (i, v) in self.all.iter_mut().enumerate() {
            let Some(t) = &v.text else { continue };
            if these.contains(t) && files.get(&v.path) != Some(t) { self.replaced[l].insert(i); }
            if here.contains(t) { self.replaced[l].insert(i); self.safe[l].remove(&i); }
            if all.contains(t) { v.gone = true; self.safe[2].remove(&i); }
        }
    }
    /// Syncia is open again on `l`, but had nothing from the other laptop yet. What a cut had left only in its own records is back now.
    /// `was`: every version that was there before the cut.
    pub fn repaired(&mut self, l: usize, was: &BTreeSet<String>, own: &BTreeSet<String>, left: &BTreeSet<String>) {
        self.down[l] = false;
        for i in std::mem::take(&mut self.sought[l]) { let t = self.all[i].text.as_ref().unwrap(); if own.contains(t) || self.shown[1 - l].contains(&i) && left.contains(t) { self.all[i].gone = false } /* one that was only on its way to the other laptop is no copy yet */ }
        // The power went on both, and the other one may still have it in what it repairs: its own repair is looked at too.
        let which = if self.down[1 - l] { 1 } else { 2 };
        for (which, now) in [(l, own), (2, left)].into_iter().take(which) { for &i in &self.safe[which] { let v = &self.all[i]; let t = v.text.as_ref().unwrap(); if (if which == 2 { !v.over } else { !self.own_over[l].contains(&i) }) && was.contains(t) && !now.contains(t) && self.broken.is_none() { self.broken = Some(format!("LOST: the power cut on laptop {l} took {t:?} of {}, which was safe {}", v.path, if which == 2 { "on one of them" } else { "there" })) } } }
    }
    /// The other laptop changed it at the same time. If a person moves it in the moment when that arrives, it may count as before or after.
    pub fn racing(&self, l: usize, path: &str) -> bool { self.all.iter().enumerate().any(|(i, v)| v.path == path && v.by != l && !self.shown[l].contains(&i) && (i >= self.old || !v.over)) || self.kinds[1 - l].contains(path) }
    /// Syncia fails or ends on `l`, before it knows what a person did just now.
    pub fn stops(&mut self, l: usize) {
        // Nobody flushes what came after its own folder was gone.
        if std::mem::take(&mut self.bare[l]) { let here = self.all.iter().filter(|v| v.by != l).map(|v| v.path.clone()); self.unflushed[l].extend(here) }
        // A new name that differs only in case waits for the old one to go. A batch that ended so is compared, not finished: a file of it that
        // the person saved again meanwhile is asked about.
        let new = &self.all[self.old..]; if self.windows && new.iter().any(|a| new.iter().any(|b| a.path != b.path && a.path.eq_ignore_ascii_case(&b.path))) { for v in new { self.vague.insert(v.path.clone()); } }
        self.arriving.extend(self.all[self.old..].iter().filter(|v| v.by != l).map(|v| v.path.clone()));
        self.unsure[l] = true; self.cut |= self.shut; for v in &self.all[self.old..] { if v.by == l { self.vague.insert(v.path.clone()); self.unflushed[l].insert(v.path.clone()); } } }
    /// These are not there just now, because Syncia replaces them. `arriving`: also those that never were there.
    pub fn stuck(&mut self, l: usize, dir: &str, here: &Files, arriving: bool) -> Vec<String> {
        let below = |p: &str| p.get(..dir.len()).is_some_and(|d| d == dir || self.windows && d.eq_ignore_ascii_case(dir)) && matches!(p.as_bytes().get(dir.len()), None | Some(b'/'));
        let all: Vec<String> = self.all.iter().enumerate().filter(|(i, v)| (arriving || v.over || v.by == l || self.shown[l].contains(i)) && below(&v.path) && v.text.is_some() && (!v.over || if self.shown[l].contains(i) { !self.replaced[l].contains(i) } else { v.by != l }) && !here.contains_key(&v.path)).map(|(_, v)| v.path.clone()).collect();
        self.vague.extend(all.iter().cloned());
        all
    }
    pub fn arriving(&mut self, l: usize) { for v in &self.all[self.old..] { if v.by != l { self.vague.insert(v.path.clone()); } } }
    /// Syncia was just stopped, and cannot look at this folder or file when it starts: it may ask once too often.
    pub fn excuse_all(&mut self, dir: &str) { for v in &self.all { if v.path.get(..dir.len()).is_some_and(|d| d.eq_ignore_ascii_case(dir)) { self.vague.insert(v.path.clone()); } } }
    /// The power goes on `l`, and Syncia could neither flush these files nor see afterwards what happened to them.
    pub fn unseen(&mut self, l: usize, paths: Vec<String>) {
        self.unsafe_now(l, &paths);
        self.new.extend(paths)
    }
    pub fn unsafe_now(&mut self, l: usize, paths: &[String]) { self.safe[l].retain(|&i| !paths.contains(&self.all[i].path)) }
    /// A person deletes this repository on `l` while Syncia has a part of it in its hands. What is still in the folder is theirs to delete.
    pub fn gave_up(&mut self, l: usize, dir: &str) {
        let git = format!("{dir}/.git");
        for i in 0..self.all.len() { if self.all[i].path.starts_with(&git) { self.replaced[l].insert(i); self.excuse(&self.all[i].path.clone()) } }
        self.excuse(&git)
    }
    /// With the repository, its person also deletes the commits of old versions of its worktree.
    pub fn no_commits(&mut self, l: usize) { for i in 0..self.all.len() { if crate::git::in_tree(&self.all[i].path) && self.all[i].path.ends_with("/.git") { self.replaced[l].insert(i); } } }
    pub fn excuse(&mut self, path: &str) { self.vague.insert(path.into()); }

    /// The list says that it is not synced. While there is a question about the list, all lines count that were in it.
    /// `asked`: a question about the list itself. Until somebody answers, what the old one hid stays hidden.
    pub fn hidden(&self, files: [&Files; 2], path: &str, asked: bool) -> bool {
        let same = !asked && files[0].get(LIST) == files[1].get(LIST);
        files[0].get(LIST).and_then(|t| t.lines().nth(1)).into_iter().filter(|_| same).chain(self.lists.iter().copied().filter(|_| !same)).any(|line| hides(line, path))
    }
    /// This repository had a file that a list hid at some time. If git tracks it later, it counts as an edit that nobody made.
    pub fn listed(&self, p: &str) -> bool { p.find("/.git").is_some_and(|n| self.all.iter().any(|v| v.path == p[..n + 5] && v.text.as_deref().is_some_and(crate::git::listed))) }
    /// `odd`: what one of the systems cannot have.
    /// At the very end, when both laptops had time to finish.
    pub fn check(&self, files: [&Files; 2], left: [&BTreeSet<String>; 2], asked: &BTreeSet<String>, odd: &BTreeSet<String>) -> Result<(), String> {
        if let Some(e) = &self.broken { return Err(e.clone()) }
        let all = |t: &String| left.iter().any(|l| l.contains(t));
        for v in self.all.iter().filter(|v| !v.over && !v.gone) { if let Some(t) = &v.text { let own_over = self.windows && self.all.iter().rev().take_while(|x| x.text != v.text).any(|x| x.by == v.by && x.path != v.path && x.path.eq_ignore_ascii_case(&v.path) || x.by == v.by && x.path == v.path); if !all(t) && !own_over { return Err(format!("LOST: {t:?}, saved as {} on laptop {}", v.path, v.by)) } } }
        for l in 0..2 { for &i in &self.shown[l] { let v = &self.all[i]; let t = v.text.as_ref().unwrap(); if !self.replaced[l].contains(&i) && !v.gone && !left[l].contains(t) { return Err(format!("LOST: {t:?} was {} on laptop {l}, and is not in its history", v.path)) } } }
        let paths: BTreeSet<&String> = files[0].keys().chain(files[1].keys()).chain(self.all.iter().map(|v| &v.path)).collect();
        for p in paths {
            let now = files.map(|f| f.get(p));
            if self.hidden(files, p, asked.contains(LIST)) || odd.contains(p) || self.adrift.contains(p) { continue }
            // Both used the name of the file or of its folder, each with other capitals. For Windows that is one, and which name stays is open.
            let spelt = |l: usize, n: usize| self.all.iter().filter(|v| v.by == l && v.path.get(..n).is_some_and(|d| d.eq_ignore_ascii_case(&p[..n])) && matches!(v.path.as_bytes().get(n), None | Some(b'/'))).map(|v| &v.path[..n]).collect::<BTreeSet<_>>();
            let recased = self.windows && p.match_indices('/').map(|m| m.0).chain([p.len()]).any(|n| { let (a, b) = (spelt(0, n), spelt(1, n)); !a.is_empty() && !b.is_empty() && a.union(&b).count() > 1 });
            if *sim_os::TALK { println!("    {p}{}: {:?}", if self.vague.contains(p) { " (vague)" } else { "" }, self.all.iter().filter(|v| v.path == *p).map(|v| (v.by, v.text.as_deref(), v.over)).collect::<Vec<_>>()) }
            // Without a question every commit that a person made stays below some branch that they can see.
            if p.contains("/.git/refs/heads/") && !self.questions && asked.is_empty() && !self.cut && !self.deleted.contains(p) && !(self.vague.contains(p) && self.deleted.contains(&p[..p.find("/refs/").unwrap()])) {
                for h in self.all.iter().filter(|v| v.path == *p && !v.over && !v.gone).filter_map(|v| v.text.as_ref()) { if !files[0].iter().any(|(q, t)| q.contains("/.git/refs/heads/") && (t == h || crate::git::after(t, h))) { return Err(format!("OUT OF SIGHT: no branch has {h} any more, which was {p}")) } }
            }
            // And a commit that somebody gave up does not come back by itself.
            if !self.questions && asked.is_empty() && !self.cut {
                for v in self.all.iter().filter(|v| v.path == *p && !v.over && !v.gone) { if let (Some(from), Some(now)) = (&v.from, now[v.by]) { if now == from || crate::git::after(now, from) { return Err(format!("NOT TOLD: {from} was given up on laptop {}, and is in {p} again", v.by)) } } }
            }
            let vague = recased || self.vague.contains(p) || self.lists.iter().any(|line| hides(line, p));
            if asked.contains(p) {
                if let Some(l) = (0..2).find(|&l| !self.cut && !vague && crate::git::is_open(l, p)) { return Err(format!("ASKED: {p} is open on laptop {l}, so it is a part of the question about its repository")) }
                let heads: BTreeSet<&Option<String>> = self.all.iter().filter(|v| v.path == *p && !v.over && !v.gone).map(|v| &v.text).collect();
                // Or there is a worktree of it, which the laptop where it was deleted did not know.
                let tree = p.ends_with("/.git") && !crate::git::in_tree(p) && now.iter().any(Option::is_none) && self.all.iter().any(|v| crate::git::in_tree(&v.path));
                if heads.len() < 2 && !tree && !(p.ends_with("/.git") && self.listed(p)) && !self.cut && self.lists.len() < 2 && !vague && !self.arriving.contains(p) { return Err(format!("ASKED without a reason: {p}: {:?} and {:?}", now[0], now[1])) }
                continue
            }
            // It cannot come before somebody says what becomes of the file with the name of its folder.
            if asked.iter().any(|q| p.strip_prefix(q.as_str()).or(q.strip_prefix(p.as_str())).is_some_and(|r| r.starts_with('/'))) { continue }
            // Nor a branch that is open in a worktree with a question.
            if asked.iter().any(|q| crate::git::in_tree(q)) && (0..2).any(|l| crate::git::is_open(l, p)) { continue }
            // Nor a worktree before its main folder.
            if p.ends_with("/.git") && !crate::git::in_tree(p) && now.iter().any(Option::is_none) && asked.iter().any(|q| crate::git::in_tree(q)) { continue }
            if crate::git::in_tree(p) && asked.iter().any(|q| q == "r/.git" || q == "s/.git") { continue }
            // Nor does anything of a repository go before it is known what is hidden.
            if asked.contains(LIST) && p.contains("/.git") { continue }
            if now[0] != now[1] { return Err(format!("DIFFERENT: {p}: {:?} and {:?}", now[0], now[1])) }
            // What a power cut left of a file may stay on one laptop with a question, but never goes to the other one as if a person had saved it.
            // Unless the list hid it at any time: then nothing is known of what it was.
            if p.ends_with("/.git") && self.listed(p) { continue }
            if now[0].is_some_and(|t| !self.lists.iter().any(|line| hides(line, p)) && !self.new.iter().any(|n| n.eq_ignore_ascii_case(p)) && !crate::git::mixed(t, self.all.iter().filter(|v| v.path == *p).filter_map(|v| v.text.as_deref())) && !self.forgotten.contains(&(p.clone(), t.clone())) && !self.ruins.iter().all(|r| r.contains(&(p.clone(), t.clone()))) && !self.all.iter().any(|v| v.text.as_ref() == Some(t))) { return Err(format!("DAMAGED: {p} is {:?} on both laptops, and nobody was asked", now[0].unwrap())) }
            if p.ends_with("-syncia") && now[0].is_some() { continue }
            if vague || self.new.iter().any(|n| n.eq_ignore_ascii_case(p)) { continue }
            let mut heads: BTreeSet<Option<&String>> = self.all.iter().filter(|v| v.path == *p && !v.over && !v.gone).map(|v| v.text.as_ref()).collect();
            // A branch that had to give way got another name.
            let all_heads = heads.len();
            if p.contains("/.git/refs/heads/") { heads.retain(|h| !h.is_some_and(|h| now[0] != Some(h) && files[0].iter().any(|(q, t)| q != p && q.starts_with(&p[..p.rfind("/refs/").unwrap()]) && (t == h || crate::git::after(t, h))))) }
            if heads.is_empty() && all_heads > 0 { continue } // to the branch that is open on the other laptop
            // Or all of it is committed, and on a branch that is still there.
            let branches = format!("{p}/refs/heads/");
            let kept = |h: &String| files[0].iter().any(|(q, t)| q.starts_with(&branches) && crate::git::has(h, t));
            if p.ends_with("/.git") && heads.contains(&now[0]) && heads.iter().all(|h| *h == now[0] || h.is_some_and(kept)) { continue }
            // Of two states of a repository, one can have all of the other. Then nobody is asked.
            let less: Vec<_> = heads.iter().copied().filter(|a| heads.iter().any(|b| a != b && matches!((a, b), (Some(a), Some(b)) if crate::git::within(a, b) || crate::git::after(b, a)))).collect();
            if less.len() < heads.len() { heads.retain(|h| !less.contains(h)) }
            if self.wiped && heads.iter().all(Option::is_none) { continue } // Syncia started anew, perhaps while the file could not be read: a deleted one may come back
            if now[0].is_some_and(|t| crate::git::mixed(t, heads.iter().flatten().map(|h| &h[..]))) { continue }
            if !heads.contains(&now[0]) && !(heads.is_empty() && now[0].is_none()) { return Err(format!("WRONG: {p} is {:?}, the person's last versions are {heads:?}", now[0])) }
            if heads.len() > 1 && heads.iter().filter(|h| h.is_some()).count() > 1 { return Err(format!("NOT TOLD: {p}: {heads:?}")) }
        }
        Ok(())
    }
}
