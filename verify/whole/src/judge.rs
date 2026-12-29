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
}
#[derive(Default)]
pub struct Judge {
    pub all: Vec<Version>,
    /// Paths where it is not clear what the person saw, for example in the moment when Syncia replaced the file. Nothing
    /// may be lost there, but Syncia may ask.
    pub vague: BTreeSet<String>,
    /// Which versions each laptop showed while all was quiet, and which the person replaced there.
    shown: [BTreeSet<usize>; 2],
    replaced: [BTreeSet<usize>; 2],
    /// After a power cut Syncia may ask once more than needed.
    pub cut: bool,
    /// So many versions there were when it was quiet the last time.
    old: usize,
    /// Syncia did not run here, or could not. What a person does then comes before it knows what it had put in place.
    pub unsure: [bool; 2],
}
impl Judge {
    fn find(&self, path: &str, text: &str) -> Option<usize> { self.all.iter().rposition(|v| v.path == path && v.text.as_deref() == Some(text)) }
    /// A person on laptop `l` saves, or deletes, where they see `saw`.
    pub fn act(&mut self, l: usize, path: &str, saw: Option<&str>, text: Option<&str>) {
        if self.unsure[l] { self.vague.insert(path.into()); }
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
        self.all.push(Version { path: path.into(), text: text.map(String::from), by: l, over: false, gone: false })
    }
    /// All is quiet, and laptop `l` shows this.
    pub fn quiet(&mut self, l: usize, files: &Files) { self.old = self.all.len(); for (p, t) in files { if let Some(v) = self.find(p, t) { self.shown[l].insert(v); } } }
    /// After a power cut on `l`: what was there before and after, and what the other laptop has.
    pub fn power(&mut self, l: usize, before: &Files, after: &Files, own: &BTreeSet<String>, left: &BTreeSet<String>) {
        self.cut = true;
        let paths: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
        for p in paths { if before.get(p) != after.get(p) { self.vague.insert(p.clone()); } }
        for &i in &self.shown[l] { let v = &self.all[i]; if !own.contains(v.text.as_ref().unwrap()) || after.get(&v.path) != v.text.as_ref() { self.replaced[l].insert(i); } }
        for v in &mut self.all { match &v.text { Some(t) if !left.contains(t) => v.gone = true, None if v.by == l && !v.over => { self.vague.insert(v.path.clone()); } _ => {} } }
    }
    /// The other laptop changed it at the same time. If a person moves it in the moment when that arrives, it may count as before or after.
    pub fn racing(&self, l: usize, path: &str) -> bool { self.all[self.old..].iter().any(|v| v.path == path && v.by != l) }
    /// Syncia fails or ends on `l`, before it knows what a person did just now.
    pub fn stops(&mut self, l: usize) { self.unsure[l] = true; for v in &self.all[self.old..] { if v.by == l { self.vague.insert(v.path.clone()); } } }
    pub fn stuck(&mut self, dir: &str, here: &Files) { for v in &self.all { if v.path.strip_prefix(dir).is_some_and(|r| r.starts_with('/')) && v.text.is_some() && !v.over && !here.contains_key(&v.path) { self.vague.insert(v.path.clone()); } } }
    pub fn excuse(&mut self, path: &str) { self.vague.insert(path.into()); }

    /// At the very end, when both laptops had time to finish.
    pub fn check(&self, files: [&Files; 2], left: [&BTreeSet<String>; 2], asked: &BTreeSet<String>) -> Result<(), String> {
        let all = |t: &String| left.iter().any(|l| l.contains(t));
        for v in self.all.iter().filter(|v| !v.over && !v.gone) { if let Some(t) = &v.text { if !all(t) { return Err(format!("LOST: {t:?}, saved as {} on laptop {}", v.path, v.by)) } } }
        for l in 0..2 { for &i in &self.shown[l] { let v = &self.all[i]; let t = v.text.as_ref().unwrap(); if !self.replaced[l].contains(&i) && !v.gone && !left[l].contains(t) { return Err(format!("LOST: {t:?} was {} on laptop {l}, and is not in its history", v.path)) } } }
        let paths: BTreeSet<&String> = files[0].keys().chain(files[1].keys()).chain(self.all.iter().map(|v| &v.path)).collect();
        for p in paths {
            let now = files.map(|f| f.get(p));
            if asked.contains(p) {
                let heads: BTreeSet<&Option<String>> = self.all.iter().filter(|v| v.path == *p && !v.over && !v.gone).map(|v| &v.text).collect();
                if heads.len() < 2 && !self.cut && !self.vague.contains(p) { return Err(format!("ASKED without a reason: {p}: {:?} and {:?}", now[0], now[1])) }
                continue
            }
            if now[0] != now[1] { return Err(format!("DIFFERENT: {p}: {:?} and {:?}", now[0], now[1])) }
            if self.vague.contains(p) { continue }
            let heads: BTreeSet<Option<&String>> = self.all.iter().filter(|v| v.path == *p && !v.over && !v.gone).map(|v| v.text.as_ref()).collect();
            if !heads.contains(&now[0]) && !(heads.is_empty() && now[0].is_none()) { return Err(format!("WRONG: {p} is {:?}, the person's last versions are {heads:?}", now[0])) }
            if heads.len() > 1 && heads.iter().filter(|h| h.is_some()).count() > 1 { return Err(format!("NOT TOLD: {p}: {heads:?}")) }
        }
        Ok(())
    }
}
