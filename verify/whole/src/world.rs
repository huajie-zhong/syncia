//! Two laptops, the network between them, and all that people, programs and the hardware do meanwhile.
use crate::{git::{self, Command, Do}, net::{Network, News}, judge::{Files, Judge, LIST}, program::{Program, What, BESIDE, LARGE, ROOT}};
use sim_os::kernel::{self, computer, world, Code, Computer, Verdict, TOP};
use std::{cell::RefCell, collections::{BTreeSet, VecDeque}, rc::Rc, time::Duration};
use serde::{Deserialize, Serialize};
use syncia_core::Keep;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum How { Over, New, Large, /** with a time in the future, as from an archive or a camera */ Dated }
/// Of a file or folder.
pub type Name = &'static str;
/// Something that happens. `l`: the laptop.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(bound(deserialize = "'de: 'static"))]
pub enum Op {
    Save { l: usize, p: Name, how: How },
    /// The person's list of what is not synced gets this line.
    List { l: usize, what: Name },
    Delete { l: usize, p: Name },
    /// A file or a folder.
    Move { l: usize, p: Name, to: Name },
    DeleteDir { l: usize, p: Name },
    /// A program opens the file and writes a part. `Close`: it writes the rest. `kind`: whether others may move the file meanwhile.
    Open { l: usize, p: Name, kind: bool },
    Close { l: usize },
    /// Nobody may read it, or everybody again.
    Shut { l: usize, p: Name },
    Free { l: usize, p: Name },
    /// Linux: a link that leads nowhere, a program that may be run, a file that belongs to somebody else.
    Point { l: usize, p: Name },
    Runnable { l: usize, p: Name },
    Foreign { l: usize, p: Name },
    Full { l: usize },
    Room { l: usize },
    /// The next call of Syncia fails.
    Fail { l: usize },
    /// The program ends at once, or as it should, and starts again.
    Kill { l: usize },
    Restart { l: usize },
    /// `names`, in 8ths of what was not flushed; `blocks`: how many of 8 blocks that were not flushed are there.
    Power { l: usize, names: u8, blocks: u8 },
    /// The network is gone and both computers know; or nobody does (`Hush`). `Link`: it is there again.
    Cut,
    Hush,
    Link,
    /// Everything on the network takes long, or not any more.
    Slow,
    /// Broadcasts do not arrive, or do again.
    Mute,
    /// The firewall of this laptop lets nobody in.
    Wall { l: usize },
    /// Another address, for example in another network.
    Address { l: usize },
    /// The lid is closed for so many seconds.
    Sleep { l: usize, seconds: u32 },
    /// The clock is set, by so many seconds.
    Clock { l: usize, seconds: i64 },
    /// Nobody does anything for so many seconds.
    Pause { seconds: u32 },
    /// The old versions take too much space, and the person deletes all but today's.
    DeleteOld { l: usize },
    Overflow { l: usize },
    /// Windows tells of changes late, until the next `Tell`.
    Late { l: usize },
    Tell { l: usize },
    /// The folder is not there, for example because its disk is not. `Empty`: another one is in its place. `Back`: the right one.
    Gone { l: usize },
    Empty { l: usize },
    Back { l: usize },
    /// A person puts this folder somewhere else and leaves a link, or takes it back. People and programs do not notice.
    /// Somebody clears Syncia's own folder, also while it runs.
    Wipe { l: usize },
    Aside { l: usize, p: Name },
    Front { l: usize },
    /// A person uses git. `slow`: Syncia does something between any two of its steps.
    Git { l: usize, what: Do, slow: bool },
}
use Op::*;
/// Each step happens so many calls of the programs after the one before, or as soon as all is quiet.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound(deserialize = "'de: 'static"))]
pub struct Case { pub windows: [bool; 2], pub steps: Vec<(u32, Op)>, pub seed: u64, /** Laptop 0 has the real folder, and the other one a copy. */ #[serde(default)] pub trial: bool }

pub const START: i64 = 1_800_000_000_000_000_000;
pub const AWAY: &str = "home/away";
pub const OTHER: &str = "home/other";
const ASIDE: &[u8] = b"/home/aside";

struct Now {
    judge: Judge,
    steps: VecDeque<(u32, Op)>,
    /// Calls until the next one.
    left: u32,
    calls: u64,
    /// When the whole folder went away.
    left_at: u64,
    n: u32,
    /// Files that a program has open: laptop, path, handle, node, its text so far.
    held: Vec<(usize, String, u32, u64, String)>,
    /// Saves that have to wait because Syncia reads the file just now.
    waits: Vec<Op>,
    /// Which folder is somewhere else.
    aside: [Name; 2],
    /// Links that a person moved.
    links: Vec<(Name, Name)>,
    fail: [bool; 2],
    /// Both laptops were done for some seconds, and nothing has happened since. A power cut now takes nothing at all.
    calm: bool,
    /// For the driver, after the call.
    kill: [Option<Op>; 2],
    delete: [bool; 2],
    net: Network,
    /// Until when each of them sleeps.
    asleep: [Option<Duration>; 2],
    /// How long nobody does anything, in seconds, once.
    rest: u32,
    /// Which laptop called what, and after how many calls each step came.
    log: Vec<(usize, &'static str)>,
    begun: Vec<usize>,
    marks: Vec<(Mark, [u64; 8])>,
    turns: usize,
    trace: bool,
    quiet: bool,
    /// It goes on and on.
    endless: bool,
    /// In a trial: how the real folder looked after people and programs did something last, and whether Syncia changed it.
    real: Option<u64>,
    touched: Option<String>,
    /// Commands of git that are not at their end.
    running: Vec<Command>,
    pause: u32,
}
type Shared = Rc<RefCell<Now>>;

pub fn dir(c: &mut Computer, path: &str, now: i64) -> Result<u64, Code> {
    let mut at = TOP;
    for name in path.split('/').filter(|n| !n.is_empty()) { at = match c.child(at, name.as_bytes()) { Ok(n) if matches!(&c.node(n).what, kernel::What::Link(to) if to == ASIDE) => c.find(TOP, ASIDE, true)?, Ok(n) => n, Err(Code::NoEntry) => c.add(at, name.as_bytes(), kernel::What::Dir(Default::default()), 0o755, now)?, Err(e) => return Err(e) } }
    Ok(at)
}
fn split(p: &str) -> (&str, &str) { p.rsplit_once('/').unwrap_or(("", p)) }
fn full(p: &str) -> String { format!("{ROOT}/{p}") }
/// All files below a folder. A repository is one of them, whatever is in it.
fn files(c: &Computer, top: &str) -> Files { let mut out = files_if(c, top, |p| !p.ends_with("~.swp")); if out.keys().any(|p| git::covered(p) || p.contains("/.git/")) { out.retain(|p, _| !git::covered(p) && !p.contains("/.git/")); out.extend(git::versions(c, top)) } out }
pub fn files_if(c: &Computer, top: &str, wanted: impl Fn(&str) -> bool) -> Files {
    let mut out = Files::new();
    let Ok(top) = c.find(TOP, top.as_bytes(), true) else { return out };
    // The link may have been moved into the folder that it points to.
    let away = c.find(TOP, ASIDE, true).ok();
    let mut left = vec![(String::new(), top, away == Some(top))];
    while let Some((at, n, behind)) = left.pop() {
        let Ok(all) = c.dir(n) else { continue };
        for (name, &id) in all { let path = if at.is_empty() { String::from_utf8_lossy(name).into_owned() } else { format!("{at}/{}", String::from_utf8_lossy(name)) }; match &c.node(id).what { kernel::What::Dir(_) => left.push((path, id, behind)), kernel::What::Link(to) if to == ASIDE => if let Some(id) = away.filter(|_| !behind) { left.push((path, id, true)) }, _ if !wanted(&path) => {} _ => { out.insert(path, text(c, id)); } } }
    }
    out
}
/// The size of all files in the history.
fn space(c: &Computer) -> u64 {
    let mut left: Vec<u64> = c.find(TOP, format!("{BESIDE}/history").as_bytes(), true).into_iter().collect();
    let mut n = 0;
    while let Some(id) = left.pop() { match &c.node(id).what { kernel::What::Dir(d) => left.extend(d.values()), kernel::What::File(_) => n += c.bytes(id).len() as u64, _ => {} } }
    n
}
/// The link to the folder that is somewhere else.
fn linked(c: &Computer) -> Option<u64> { c.nodes.iter().filter(|n| matches!(&n.1.what, kernel::What::Link(to) if to == ASIDE)).map(|n| *n.0).find(|&n| c.path(n).is_some_and(|p| p.starts_with(format!("/{ROOT}/").as_bytes()) || p.starts_with(b"/home/away/"))) }
/// A link counts as its target.
fn text(c: &Computer, id: u64) -> String { match &c.node(id).what { kernel::What::Link(to) => String::from_utf8_lossy(to).into_owned(), _ => short(c.bytes(id)) } }
/// Windows takes names that differ only in case for the same: the one that is there.
fn known(l: usize, p: Name) -> Name {
    computer(l, |c, _| {
        if !c.windows { return p }
        let (mut at, mut out) = (c.find(TOP, ROOT.as_bytes(), true).ok(), vec![]);
        for name in p.split('/') {
            let low = name.to_lowercase();
            let there = at.and_then(|d| c.dir(d).ok()).and_then(|d| d.iter().find(|x| String::from_utf8_lossy(x.0).to_lowercase() == low)).map(|(k, n)| (String::from_utf8_lossy(k).into_owned(), *n));
            at = there.as_ref().map(|t| t.1);
            out.push(there.map_or(name.to_string(), |t| t.0))
        }
        let out = out.join("/");
        if out == p { p } else { Box::leak(out.into_boxed_str()) }
    })
}
/// A large file is its text again and again.
pub fn short(bytes: &[u8]) -> String { let s = String::from_utf8_lossy(bytes).into_owned(); match s.split_once('|') { Some((a, rest)) if rest.len() + a.len() + 1 >= LARGE && s == long(a) => a.into(), _ => s } }
fn long(text: &str) -> String { let mut s = String::new(); while s.len() <= LARGE { s += text; s += "|" } s }
/// The person's folder, also while it is somewhere else.
fn own_top(c: &Computer) -> &'static str { if c.find(TOP, AWAY.as_bytes(), true).is_ok() { AWAY } else { ROOT } }
fn own(c: &Computer) -> Files { files(c, own_top(c)) }
fn everywhere(c: &Computer) -> BTreeSet<String> {
    let own = files_if(c, BESIDE, |p| p.starts_with("history/") || p.starts_with("work/") || p.starts_with("large/")).into_values();
    files(c, ROOT).into_values().chain(files(c, AWAY).into_values()).chain(files(c, OTHER).into_values()).chain(files(c, "home/aside").into_values()).chain(own).chain(git::whole(c)).collect()
}

/// Every version on laptop `l`, and every one on either.
fn left_on(l: usize) -> (BTreeSet<String>, BTreeSet<String>) {
    let left = (0..2).flat_map(|m| computer(m, |c, _| if m == l { everywhere(c) } else { files_if(c, BESIDE, |p| p.starts_with("history/") || p.ends_with(".old") || p.ends_with(".new")).into_values().chain([ROOT, AWAY, OTHER, "home/aside"].iter().flat_map(|t| files(c, t).into_values())).chain(git::whole(c)).collect() })).collect();
    (computer(l, |c, _| everywhere(c)), left)
}

impl Now {
    fn text(&mut self, l: usize) -> String { self.n += 1; format!("{}{}", ["v", "a"][l], self.n) }
    fn saw(&self, l: usize, p: &str) -> Option<String> { computer(l, |c, _| c.find(TOP, full(p).as_bytes(), false).ok().filter(|&n| !matches!(c.node(n).what, kernel::What::Dir(_))).map(|n| text(c, n))) }
    /// `Err`: later.
    fn act(&mut self, op: &Op) -> Result<(), Code> {
        // Nobody works on a laptop that sleeps, or in a folder that is not there.
        if let Save { l, .. } | List { l, .. } | Delete { l, .. } | Move { l, .. } | DeleteDir { l, .. } | Open { l, .. } | Close { l } | Point { l, .. } | Runnable { l, .. } | Foreign { l, .. } | Git { l, .. } = op { if self.asleep[*l].is_some() || computer(*l, |c, _| c.off) || !self.quiet && computer(*l, |c, _| c.find(TOP, AWAY.as_bytes(), true).is_ok()) { return Err(Code::NoEntry) } }
        let mut op = op.clone();
        if let Delete { l, p } | Move { l, p, .. } | Open { l, p, .. } | DeleteDir { l, p } = &mut op { *p = known(*l, p) }
        if let Move { l, to, .. } | Save { l, p: to, how: How::New } = &mut op { let (d, name) = split(to); let d = known(*l, Box::leak(d.to_string().into_boxed_str())); if d != split(to).0 { *to = Box::leak(format!("{d}/{name}").into_boxed_str()) } }
        let op = &op;
        // A command of git goes on in a folder that is moved away, and git does not promise what comes of that.
        if let Move { l, .. } | DeleteDir { l, .. } | Gone { l } | Empty { l } = op { if self.running.iter().any(|c| c.l == *l) { return Err(Code::Exists) } }
        match op.clone() {
            Save { l, p, .. } if git::astray(l, p) => return Err(Code::NoEntry),
            Save { .. } | List { .. } => {
                let (l, p, how) = match *op { Save { l, p, how } => (l, p, how), List { l, .. } => (l, LIST, How::New), _ => unreachable!() };
                let old = known(l, p);
                let saw = self.saw(l, old);
                // The other laptop moved the link that leads there, and this one does not know it yet.
                for (from, to) in &self.links { if let Some(rest) = old.strip_prefix(from).filter(|r| r.starts_with('/')) { self.judge.excuse(old); self.judge.excuse(&format!("{to}{rest}")) } }
                // Saved under the old name, or the file gets the new one.
                let p = if how == How::New { p } else { old };
                let mut text = self.text(l);
                if let List { what, .. } = op { text = format!("# {text}\n{what}\n"); self.judge.lists.push(what) }
                let bytes = if how == How::Large { long(&text) } else { text.clone() };
                let id = kernel::handle();
                computer(l, |c, now| {
                    let (d, name) = split(p);
                    let d = dir(c, &full(d), now)?;
                    let full_disk = c.full;
                    if full_disk { return Err(Code::Full) }
                    let there = c.child(d, name.as_bytes()).ok();
                    if there.is_some_and(|n| matches!(c.node(n).what, kernel::What::Dir(_))) { return Err(Code::IsDir) }
                    if how != How::New && there.is_some_and(|n| matches!(c.node(n).what, kernel::What::Link(_))) { return Err(Code::Loop) }
                    let new = [name.as_bytes(), b"~.swp"].concat();
                    let node = match there { Some(n) if how != How::New => n, _ => { let _ = c.remove(d, &new, false, now); c.add(d, if how == How::New { &new } else { name.as_bytes() }, kernel::What::File(0), 0o644, now)? } };
                    c.open(id, node, kernel::READ | kernel::WRITE, 7, false)?;
                    let r = c.set_len(id, 0, now).and_then(|_| c.write_at(id, 0, bytes.as_bytes(), now));
                    c.close(id);
                    r?;
                    if how == How::Dated { c.date(node, START + 8 * 3_600_000_000_000, now) }
                    if how == How::New { if let Err(e) = c.rename((d, &new), (d, name.as_bytes()), true, now) { let _ = c.remove(d, &new, false, now); return Err(e) } }
                    Ok(())
                })?;
                if p != old && saw.is_some() { self.judge.act(l, old, saw.as_deref(), None); self.judge.act(l, p, None, Some(&text)) } else { self.judge.act(l, p, saw.as_deref(), Some(&text)) }
                // Through a link that came from the other laptop, it is saved in another folder of this one.
                let aside = self.aside[l];
                let at = computer(l, |c, _| c.find(TOP, full(p).as_bytes(), true).ok().and_then(|n| c.path(n))).map(|at| String::from_utf8_lossy(&at).into_owned());
                if let Some(rest) = at.as_deref().and_then(|at| at.strip_prefix("/home/aside")) { if aside.is_empty() || !p.starts_with(aside) { self.judge.excuse(p); self.judge.excuse(&format!("{aside}{rest}")) } }
            }
            Point { l, p } => {
                let saw = self.saw(l, p);
                let text = self.text(l);
                computer(l, |c, now| { if c.windows { return Err(Code::Invalid) } if c.full { return Err(Code::Full) } let (d, name) = split(p); let d = dir(c, &full(d), now)?; if c.child(d, name.as_bytes()).is_ok() { c.remove(d, name.as_bytes(), false, now)? } c.add(d, name.as_bytes(), kernel::What::Link(text.clone().into_bytes()), 0o777, now) })?;
                self.judge.act(l, p, saw.as_deref(), Some(&text))
            }
            Runnable { l, p } | Foreign { l, p } => {
                if matches!(op, Runnable { .. }) && computer(1 - l, |c, _| c.windows) { return Err(Code::Invalid) } // such a pair is refused
                computer(l, |c, now| { let n = c.find(TOP, full(p).as_bytes(), false)?; if c.windows || !matches!(c.node(n).what, kernel::What::File(_)) { return Err(Code::Invalid) } if matches!(op, Runnable { .. }) { c.rights(n, 0o755, now) } else { c.own(n, false, now); Ok(()) } })?;
                self.judge.excuse(p); // that is a change too
                self.judge.kinds[l].insert(p.into());
            }
            Delete { l, p } => {
                let saw = self.saw(l, p).ok_or(Code::NoEntry)?;
                computer(l, |c, now| { let (d, name) = split(p); let d = c.find(TOP, full(d).as_bytes(), true)?; c.remove(d, name.as_bytes(), false, now) })?;
                // It had come only just now, and Syncia has not looked at it since: it may come again.
                // On a slow network the other laptop may still hear of the file, and a question about it stays.
                if self.judge.racing(l, p) || self.net.wires.borrow().slow { self.judge.excuse(p) }
                self.judge.act(l, p, Some(&saw), None)
            }
            // Into itself: only a link would let that happen, and it would end up inside the folder that it leads to.
            Move { p, to, .. } if to.strip_prefix(p).is_some_and(|r| r.starts_with('/')) => return Err(Code::Invalid),
            Move { l, p, to } => {
                let (before, from) = computer(l, |c, _| (files(c, ROOT), c.find(TOP, full(p).as_bytes(), false)));
                from?;
                let link = computer(l, |c, _| linked(c).is_some());
                for path in self.judge.stuck(l, p, &before, true) { self.judge.excuse(&path.replacen(p, to, 1)) }
                computer(l, |c, now| { let (a, an) = split(p); let (b, bn) = split(to); let a = c.find(TOP, full(a).as_bytes(), true)?; if c.child(a, an.as_bytes()).is_err() { return Err(Code::NoEntry) } let b = dir(c, &full(b), now)?; c.rename((a, an.as_bytes()), (b, bn.as_bytes()), false, now) })?;
                // It belongs to another folder now, and that is a change of it.
                if git::repair(l) { self.judge.excuse("w/.git") }
                // Other laptops see a link that is moved, and not what is behind it.
                if link { self.links.push((p, to)); self.judge.excuse_all(p); let there = computer(1 - l, |c, _| files(c, ROOT)); for q in before.keys().chain(there.keys()) { if let Some(rest) = q.strip_prefix(&format!("{p}/")) { self.judge.excuse(&format!("{to}/{rest}")) } } }
                let below = format!("{p}/");
                for (path, text) in &before { let new = if path == p { to.to_string() } else if let Some(rest) = path.strip_prefix(&below) { format!("{to}/{rest}") } else { continue }; if new.contains("~.swp") { continue } if self.judge.racing(l, path) { self.judge.excuse(&new); self.judge.excuse(path) } self.judge.act(l, path, Some(text), None); self.judge.act(l, &new, None, Some(text)); for h in &mut self.held { /* unless Syncia had just taken that one out, and this was saved in the gap */ if h.0 == l && h.1 == *path && computer(l, |c, _| c.path(h.3)).is_some_and(|at| at == format!("/{}", full(&new)).as_bytes() || at.starts_with(ASIDE)) { self.judge.excuse(path); self.judge.excuse(&new); h.1 = new.clone() } } }
            }
            // Its worktree would be left, and belong to nothing.
            DeleteDir { l, p } if git::REPOS.contains(&p) && computer(l, |c, _| c.find(TOP, full(git::TREE).as_bytes(), true).is_ok()) => return Err(Code::Invalid),
            DeleteDir { l, p } if git::REPOS.contains(&p) || p == git::TREE => {
                // Syncia has a part of it in its hands, and may put that back.
                if git::moving(l) { self.judge.gave_up(l, p) }
                if git::REPOS.contains(&p) { self.judge.no_commits(l) }
                computer(l, |c, now| {
                while let Some(d) = deepest(c, &full(p)) {
                    let all: Vec<Vec<u8>> = c.dir(d)?.keys().cloned().collect();
                    for name in all { c.remove(d, &name, false, now)? }
                    let (a, name) = c.parent(d).unwrap();
                    c.remove(a, &name, true, now)?
                }
                git::deleted(l, p);
                Ok(())
            })?
            }
            Git { l, what, slow } => {
                if self.running.iter().any(|c| c.l == l) { return Err(Code::Exists) }
                let text = self.text(l);
                let repo = computer(l, |c, _| git::REPOS.into_iter().find(|r| c.find(TOP, format!("{ROOT}/{r}/.git/HEAD").as_bytes(), true).is_ok())).unwrap_or("r");
                // The other laptop has it open, or had it when it heard last. It may come again from there.
                if let Do::Drop(b) = &what { self.judge.excuse(&format!("{repo}/.git/refs/heads/{b}")) }
                self.running.push(Command::new(l, repo, what, text, if slow { self.pause } else { 0 })?);
                if !slow { let i = self.running.len() - 1; while self.git(i) {} }
            }
            DeleteDir { l, p } => {
                let below = format!("{p}/");
                let all: Vec<String> = computer(l, |c, _| files(c, ROOT)).into_keys().filter(|f| f.starts_with(&below)).collect();
                if all.is_empty() { return Err(Code::NoEntry) }
                for f in all { let Some(saw) = self.saw(l, &f) else { continue }; if computer(l, |c, now| { let (d, name) = split(&f); let d = c.find(TOP, full(d).as_bytes(), true)?; c.remove(d, name.as_bytes(), false, now) }).is_ok() { if self.judge.racing(l, &f) { self.judge.excuse(&f) } self.judge.act(l, &f, Some(&saw), None) } }
                computer(l, |c, now| { while let Some(d) = deepest(c, &full(p)) { let (a, name) = c.parent(d).unwrap(); if c.remove(a, &name, true, now).is_err() { break } } })
            }
            Open { l, p, kind } => {
                if self.held.iter().any(|h| h.0 == l) { return Err(Code::Exists) }
                let saw = self.saw(l, p).ok_or(Code::NoEntry)?;
                let text = self.text(l);
                let id = kernel::handle();
                let node = computer(l, |c, now| { if c.full { return Err(Code::Full) } let n = c.find(TOP, full(p).as_bytes(), true)?; c.open(id, n, kernel::READ | kernel::WRITE, if kind { 7 } else { 3 }, false)?; if c.set_len(id, 0, now).and_then(|_| c.write_at(id, 0, text.as_bytes(), now)).is_err() { c.close(id); return Err(Code::Full) } Ok(n) })?;
                self.judge.act(l, p, Some(&saw), Some(&text));
                self.held.push((l, p.into(), id, node, text))
            }
            Close { l } => {
                let Some(i) = self.held.iter().position(|h| h.0 == l) else { return Err(Code::NoEntry) };
                let (_, p, id, node, half) = self.held.remove(i);
                let (r, at, saw, text) = computer(l, |c, now| { let saw = short(c.bytes(node)); let r = c.write_at(id, half.len() as u64, b"+", now); let at = c.path(node); let text = short(c.bytes(node)); c.close(id); (r, at, saw, text) });
                r?;
                let here = at.as_deref() == Some(format!("/{}", full(&p)).as_bytes());
                if !here { self.judge.excuse(&p) }
                // Its folder was moved in the moment in which Syncia had taken the file out.
                if let Some(q) = at.as_deref().filter(|_| !here).and_then(|q| std::str::from_utf8(q).ok()).and_then(|q| q.strip_prefix(&format!("/{ROOT}/"))) { self.judge.excuse(q) }
                if at.is_some() { self.judge.act(l, &p, Some(&saw), Some(&text)) } // otherwise the person had deleted it
            }
            Shut { l, p } => {
                computer(l, |c, now| { let n = c.find(TOP, full(p).as_bytes(), true)?; c.rights(n, 0, now) })?;
                // The power just went, and Syncia cannot see any more what that did to this file.
                if self.judge.down[l] { let below = computer(l, |c, _| files(c, ROOT)).into_keys().filter(|q| q == p || q.starts_with(&format!("{p}/"))).collect::<Vec<_>>(); self.judge.unsafe_now(l, &below) }
                // Syncia is just replacing one of its files, and can neither go on nor back.
                let here = computer(l, |c, _| files(c, ROOT));
                let seen = self.held.is_empty(); // what is shown is noted only while no program holds a file
                self.judge.stuck(l, p, &here, !seen);
                // Not started since a power cut: it cannot see what that did to them.
                if self.judge.unsure[l] { self.judge.excuse_all(p) }
                if self.judge.down[l] { self.judge.new.extend(here.into_keys().filter(|x| x.strip_prefix(p).is_some_and(|r| r.is_empty() || r.starts_with('/')))) }
                self.judge.shut = true
            }
            Free { l, p } => { self.judge.unseen(l, vec![p.into()]); computer(l, |c, now| { let n = c.find(TOP, full(p).as_bytes(), true)?; let m = if matches!(c.node(n).what, kernel::What::Dir(_)) { 0o755 } else { 0o644 }; c.rights(n, m, now) })? }
            Full { l } => { (self.judge.full[l], self.judge.tight[l]) = (true, true); computer(l, |c, _| c.full = true) }
            Room { l } => { self.judge.tight[l] = false; computer(l, |c, _| c.full = false) }
            Fail { l } => self.fail[l] = true,
            Kill { l } | Restart { l } | Power { l, .. } if self.kill[l].is_some() => return Err(Code::Exists),
            Restart { l } => self.kill[l] = Some(op.clone()),
            // In the middle of whatever it does.
            Kill { l } => { computer(l, |c, _| c.off = true); self.kill[l] = Some(op.clone()) }
            Power { l, .. } => { computer(l, |c, _| c.off = true); self.kill[l] = Some(op.clone()) }
            Cut => { let mut w = self.net.wires.borrow_mut(); w.down = true; w.reset() }
            Hush => self.net.wires.borrow_mut().down = true,
            Link => self.net.wires.borrow_mut().down = false,
            Slow => { let mut w = self.net.wires.borrow_mut(); w.slow = !w.slow }
            Mute => { let mut w = self.net.wires.borrow_mut(); w.mute = !w.mute }
            Wall { l } => { let mut w = self.net.wires.borrow_mut(); if w.wall[1 - l] { return Err(Code::Exists) } w.wall[l] = true }
            Address { l } => self.net.wires.borrow_mut().moved(l),
            Clock { l, seconds } => computer(l, |c, _| c.wrong += seconds * 1_000_000_000),
            Pause { seconds } => self.rest = seconds,
            DeleteOld { l } => self.delete[l] = true,
            Sleep { l, seconds } => { if self.asleep[l].is_some() { return Err(Code::Exists) } self.asleep[l] = Some(real() + Duration::from_secs(seconds as u64)); self.net.wires.borrow_mut().awake[l] = false }
            Overflow { l } => computer(l, |c, _| { let w = c.windows; for r in c.reports.values_mut() { r.overflow(w) } }),
            Late { l } => computer(l, |c, _| c.late = true),
            Tell { l } => computer(l, |c, _| { c.late = false; c.answer(); c.catch_up() }),
            Empty { .. } if self.judge.wiped => return Err(Code::NoEntry),
            Gone { l } | Empty { l } => {
                self.left_at = self.calls;
                computer(l, |c, now| { let home = c.find(TOP, b"home", true)?; if c.child(home, b"away").is_ok() { return Err(Code::Exists) } c.rename((home, b"files"), (home, b"away"), false, now)?; if matches!(op, Empty { .. }) { self.judge.cut = true; c.add(home, b"files", kernel::What::Dir(Default::default()), 0o755, now)?; } Ok(()) })?;
                // What arrives just then may be in place and not noted yet. If it changes there meanwhile, Syncia asks once too often.
                self.judge.arriving(l)
            }
            Wipe { l } => {
                if self.judge.down[l] { return Err(Code::NoEntry) } // not in the second in which Syncia repairs after a power cut: it says that its records are damaged
                if computer(l, |c, _| c.find(TOP, AWAY.as_bytes(), true).is_ok()) { return Err(Code::NoEntry) } // it would take the other folder for the right one, and copy everything into it
                let (_, before) = left_on(l);
                // A repository that Syncia takes away just now is in pieces there until the next batch.
                if computer(l, |c, _| files_if(c, BESIDE, |p| p.starts_with("work/")).keys().any(|p| p.ends_with(".old") || p.ends_with(".journal"))) { self.judge.apart(l) }
                computer(l, |c, now| { let mut left = vec![c.find(TOP, BESIDE.as_bytes(), true)?]; let mut dirs = vec![]; while let Some(d) = left.pop() { dirs.push(d); let all: Vec<(Vec<u8>, u64)> = c.dir(d)?.iter().map(|x| (x.0.clone(), *x.1)).collect(); for (name, n) in all { if c.dir(n).is_ok() { left.push(n) } else { let _ = c.remove(d, &name, false, now); } } } for d in dirs.into_iter().rev() { if let Some((a, name)) = c.parent(d) { let _ = c.remove(a, &name, true, now); } } Ok(()) })?;
                let (own, left) = left_on(l);
                let here = computer(l, |c, _| files(c, ROOT));
                self.judge.wipe(l, &here, &before, &own, &left)
            }
            Aside { l, p } => {
                let mut here = computer(l, |c, now| { let was = files(c, ROOT); let home = c.find(TOP, b"home", true)?; let n = c.find(TOP, full(p).as_bytes(), true)?; c.dir(n)?; let (d, name) = c.parent(n).unwrap(); if c.child(home, b"aside").is_ok() || matches!(op, Aside { .. }) && linked(c).is_some() { return Err(Code::Exists) } c.rename((d, &name), (home, b"aside"), false, now)?; c.add(d, &name, kernel::What::Link(ASIDE.to_vec()), 0o777, now)?; Ok(was) })?;
                self.aside[l] = p;
                here.retain(|p, _| !self.judge.racing(l, p));
                self.judge.stuck(l, p, &here, true);
                if self.judge.unsure[l] { self.judge.excuse_all(p) }
                self.judge.shut = true
            }
            // After a power cut the link may be missing.
            Front { l } => {
                let before: Vec<String> = computer(l, |c, _| files(c, "home/aside")).into_keys().collect(); let aside = self.aside[l];
                computer(l, |c, now| { let home = c.find(TOP, b"home", true)?; if aside.is_empty() { c.child(home, b"aside")?; } let link = c.find(TOP, full(aside).as_bytes(), false).ok().filter(|&n| !aside.is_empty() && matches!(&c.node(n).what, kernel::What::Link(to) if to == ASIDE)).or_else(|| linked(c)); let (d, name) = match link { Some(n) => { let (d, name) = c.parent(n).unwrap(); c.remove(d, &name, false, now)?; (d, name) } None => { let (d, name) = split(aside); (dir(c, &full(d), now)?, name.into()) } }; c.child(home, b"aside")?; let moved = c.rename((home, b"aside"), (d, &name), false, now); if let (Err(_), Some(_)) = (&moved, link) { c.add(d, &name, kernel::What::Link(ASIDE.to_vec()), 0o777, now)?; } moved })?;
                // The link had moved, and what was saved behind it has another name now.
                for p in computer(l, |c, _| files(c, ROOT)).into_keys() { if !p.starts_with(&format!("{aside}/")) && before.iter().any(|b| p.strip_suffix(b.as_str()).is_some_and(|d| d.ends_with('/'))) { self.judge.excuse(&p) } }
                // It was out of sight, perhaps while the power went.
                if self.judge.went[l] { let new = computer(l, |c, _| files(c, ROOT)).into_keys().filter(|p| before.iter().any(|b| p.strip_suffix(b.as_str()).is_some_and(|d| d.ends_with('/')))).collect(); self.judge.unseen(l, new) }
            }
            Back { l } => {
                // Gone and back within one batch or one look, a few thousandths of a second: Syncia looks for the folder
                // before and after each. What it then takes for missing is found by the daily look at everything.
                // Linux tells that the folder itself was moved.
                if self.calls - self.left_at < 40 && computer(l, |c, _| c.find(TOP, AWAY.as_bytes(), true).is_ok()) { let at = if computer(l, |c, _| c.windows) { &[ROOT, AWAY][..] } else { &[ROOT] }; for at in at { self.judge.adrift.extend(computer(l, |c, _| files(c, at)).into_keys()) } }
                computer(l, |c, now| { let home = c.find(TOP, b"home", true)?; c.child(home, b"away")?; if c.child(home, b"files").is_ok() { if c.remove(home, b"files", true, now).is_err() { c.rename((home, b"files"), (home, b"other"), false, now)? } } c.rename((home, b"away"), (home, b"files"), false, now) })?
            }
        }
        Ok(())
    }
    /// Only people change the real folder. `false`: they just did.
    fn untouched(&mut self, look: bool) {
        let Some(was) = self.real else { return };
        let now = computer(0, |c, _| print(c));
        if look && now != was && self.touched.is_none() { self.touched = Some(format!("TOUCHED: the real folder of a trial, before call {}", self.calls)) }
        self.real = Some(now)
    }
    fn happen(&mut self, op: Op) {
        self.untouched(true);
        self.happens(op);
        self.untouched(false)
    }
    fn happens(&mut self, op: Op) {
        self.calm &= matches!(op, Power { .. });
        // What a person does in a repository makes another version of all of it.
        let inside = match &op { Save { l, p, .. } | Delete { l, p } | Open { l, p, .. } | DeleteDir { l, p } if git::covered(&format!("{p}/")) => Some(*l), Close { l } => Some(*l), Move { l, p, to } if git::covered(p) || git::covered(to) => Some(*l), _ => None };
        let before = inside.map(|l| computer(l, |c, _| git::versions(c, own_top(c))));
        let r = self.act(&op);
        if let (Some(l), Some(before)) = (inside, before) { self.versions(l, before, matches!(op, DeleteDir { .. })) }
        if self.trace { println!("    @{} {op:?}{}", self.calls, match &r { Ok(()) => String::new(), Err(e) => format!(": {e:?}") }) }
        // Syncia reads the file: the program that saves tries again.
        if matches!(r, Err(Code::Sharing | Code::Again)) { self.waits.push(op) }
    }
    fn versions(&mut self, l: usize, before: Files, gone: bool) {
        let after = computer(l, |c, _| git::versions(c, own_top(c)));
        let all: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
        for p in all { if before.get(p) != after.get(p) {
            // Or Syncia just had it in pieces. Then nobody has seen what comes of it.
            if gone && self.judge.racing(l, p) || p.ends_with("/.git") && git::moving(l) { self.judge.excuse(p) }
            self.judge.act(l, p, before.get(p).map(|t| &t[..]), after.get(p).map(|t| &t[..]));
            if p.ends_with("/.git") && !after.contains_key(p) { self.judge.end(l, p) }
        } }
    }
    /// The next step of a command. `false`: it has ended.
    fn git(&mut self, i: usize) -> bool {
        self.untouched(true);
        let l = self.running[i].l;
        self.calm = false;
        let before = computer(l, |c, _| git::versions(c, own_top(c)));
        let r = self.running[i].step();
        self.versions(l, before, false);
        self.untouched(false);
        if r == Ok(false) { return true }
        let mut c = self.running.remove(i);
        c.end(r.is_ok());
        if self.trace { println!("    @{} git on {l} ends: {r:?}", self.calls) }
        if r == Err("OVERWRITTEN".into()) && self.touched.is_none() { self.touched = Some(format!("OVERWRITTEN: git on laptop {l} read the index, Syncia put another one in place, and git replaced that")) }
        if let (Some(commit), Ok(_)) = (c.merged, r) { self.judge.join(l, &commit, c.repo == git::TREE) }
        false
    }
    fn due(&mut self) {
        for op in std::mem::take(&mut self.waits) { self.happen(op) }
        while self.left == 0 { let Some((_, op)) = self.steps.pop_front() else { self.left = u32::MAX; return }; self.left = self.steps.front().map_or(u32::MAX, |s| s.0); self.begun.push(self.log.len()); self.happen(op) }
    }
}
/// A folder with no other one in it.
fn deepest(c: &Computer, top: &str) -> Option<u64> { let mut at = c.find(TOP, top.as_bytes(), true).ok()?; loop { match c.dir(at).ok()?.values().find(|n| c.dir(**n).is_ok()) { None => return Some(at), Some(&n) => at = n } } }

pub struct Outcome { /** For each call, if asked for. */ pub marks: Vec<(Mark, [u64; 8])>, pub calls: u64, pub seconds: u64, pub log: Vec<(usize, &'static str)>, pub steps: Vec<usize> }
/// Everything of one case. `Err`: what must never happen.
/// Everything about the files in the person's folder, and about their folders.
fn print(c: &Computer) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    let mut left: Vec<u64> = [ROOT, AWAY].iter().filter_map(|t| c.find(TOP, t.as_bytes(), true).ok()).collect();
    while let Some(id) = left.pop() {
        let n = c.node(id);
        (id, n.mode, n.modified, n.changed).hash(&mut h);
        match &n.what { kernel::What::Dir(d) => { d.hash(&mut h); left.extend(d.values()) } kernel::What::Link(to) => to.hash(&mut h), kernel::What::File(_) => c.bytes(id).hash(&mut h) }
    }
    h.finish()
}
pub fn run(case: &Case, trace: bool) -> Result<Outcome, String> { play(case, trace, false) }
pub fn play(case: &Case, trace: bool, marks: bool) -> Result<Outcome, String> {
    kernel::start(&case.windows, case.seed);
    git::start(case.steps.iter().filter_map(|s| if let List { what, .. } = &s.1 { Some(*what) } else { None }).collect());
    for m in 0..2 { computer(m, |c, now| { dir(c, ROOT, now).unwrap(); if case.seed % 2 == 1 { c.grain = 1 } }); Program::first(m); computer(m, |c, _| { c.settle(); if marks { c.counted = c.find(TOP, ROOT.as_bytes(), true).ok() } }) }
    let shared: Shared = Rc::new(RefCell::new(Now { judge: Judge::new(case.windows[0]), steps: case.steps.iter().cloned().collect(), left: case.steps.first().map_or(u32::MAX, |s| s.0), calls: 0, left_at: 0, n: 0, held: vec![], aside: [""; 2], links: vec![], waits: vec![], calm: false, fail: [false; 2], kill: [None, None], delete: [false; 2], rest: 0, net: Network::new(trace && *sim_os::TALK), asleep: [None, None], log: vec![], begun: vec![], marks: vec![], turns: 0, trace, quiet: false, endless: false, real: case.trial.then_some(0), touched: None, running: vec![], pause: [0, 30, 150, 1000][case.seed as usize % 4] }));
    shared.borrow_mut().untouched(false);
    let hooked = shared.clone();
    kernel::hook(Some(Rc::new(move |m, name| {
        let mut n = hooked.borrow_mut();
        n.calls += 1;
        if !n.quiet { let off = world(|w| w.all[m].off); n.log.push((m, if off { "off" } else { name })) }
        if n.trace && *sim_os::CALLS { println!("      {} {m} {name}", n.calls) }
        n.left = n.left.saturating_sub(if n.left == u32::MAX { 0 } else { 1 });
        if !n.quiet { n.due(); for l in 0..2 { if n.asleep[l].is_none() && computer(l, |c, _| !c.off && c.find(TOP, AWAY.as_bytes(), true).is_err()) { if let Some(i) = n.running.iter().position(|c| c.l == l) { if name == "git_commands" && l == m { n.running[i].hurry() } n.git(i); } } } }
        if marks && !n.quiet { let mark = Mark::new((n.turns, n.begun.len()), m); let cuts = if READS.contains(&name) { [0; 8] } else { std::array::from_fn(|i| CUTS.get(i).map_or_else(|| after(m, [CUTS[4], CUTS[1]][i - 6], true), |c| after(m, *c, false))) }; n.marks.push((mark, cuts)) }
        if n.calls > 200_000 { n.endless = true; return Verdict::Fail(Code::Broken) }
        if std::mem::take(&mut n.fail[m]) { Verdict::Fail(Code::Broken) } else { Verdict::Go }
    })));
    let mut r = drive(&shared, case, trace);
    { let mut n = shared.borrow_mut(); n.untouched(true); if let Some(e) = n.touched.take() { r = Err(e) } }
    if shared.borrow().endless { r = Err("ENDLESS".into()) }
    kernel::hook(None);
    kernel::stop();
    let n = &mut *shared.borrow_mut();
    let (log, steps, marks) = (std::mem::take(&mut n.log), std::mem::take(&mut n.begun), std::mem::take(&mut n.marks));
    r.map(|_| Outcome { marks, calls: n.calls, seconds: (world(|w| w.now) - START) as u64 / 1_000_000_000, log, steps })
}

/// The power goes: `names` and `blocks` eighths of what was not flushed are on the disk.
fn cut(c: &mut Computer, names: u8, blocks: u8) {
    let mut i = blocks as u64;
    c.cut((c.states() - 1) * names.min(8) as usize / 8, || { i = i.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407 + blocks as u64); (i >> 40) % 8 < blocks as u64 });
}
/// These calls change nothing.
pub const READS: &[&str] = &["off", "boot", "canonicalize", "clone", "exists", "git_commands", "info", "list", "lock", "metadata", "name", "open", "read", "stat", "watch"];
/// The state before a call, as far as something that happens there can differ from the same before another call.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Mark {
    /// Steps of the two programs, and of the case. Only between them the network and the other laptop take part.
    pub turn: (usize, usize),
    /// How often each laptop's Syncia (or a person) looked at the synced folder there, or changed it, and when Syncia last
    /// asked the disk for the time: it compares that with the times of files.
    pub folder: [(u64, u64); 2],
    /// How often each asked for the time of day.
    pub asked: [u64; 2],
    /// The disk of the laptop that calls, and what a judge knows of it.
    pub disk: u64, pub seen: u64,
}
impl Mark {
    fn new(turn: (usize, usize), l: usize) -> Mark {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let folder = world(|w| [0, 1].map(|l| { let c = &w.all[l]; (c.count.get(), c.find(TOP, format!("{BESIDE}/clock").as_bytes(), true).map_or(0, |n| c.node(n).modified as u64)) }));
        let asked = world(|w| [0, 1].map(|l| w.all[l].asked.get()));
        world(|w| { let c = &mut w.all[l]; let was = c.counted.take(); let mut h = DefaultHasher::new(); (own(c), everywhere(c)).hash(&mut h); let m = Mark { turn, folder, asked, disk: c.looks(), seen: h.finish() }; c.counted = was; m })
    }
}
/// What the disk of laptop `l` would be after a power cut now. `emptied`: and after somebody made the disk write its cache.
fn after(l: usize, (names, blocks): (u8, u8), emptied: bool) -> u64 { let mut c = world(|w| w.all[l].clone()); c.counted = None; if emptied && c.windows { c.empty_cache() } cut(&mut c, names, blocks); c.looks() }
/// The ways in which the power goes in the systematic search.
pub const CUTS: [(u8, u8); 6] = [(0, 0), (0, 8), (4, 0), (4, 8), (8, 0), (8, 8)];

struct Laptops { trial: bool, /** Parts of large files that were sent, while nothing happens. */ parts: Option<u32>, on: [Option<Program>; 2], said: [Option<String>; 2], failed: [bool; 2], trace: bool, turns: u32, done: bool, /** What was on a laptop before the power went, until Syncia is open there again. */ cut: [Option<BTreeSet<String>>; 2] }
fn real() -> Duration { Duration::from_nanos((world(|w| w.now) - START) as u64) }
/// What the clock of this laptop's programs says.
fn clock(l: usize) -> Duration { Duration::from_nanos((world(|w| w.now - w.all[l].slept) - START) as u64) }

impl Laptops {
    fn step(&mut self, now: &Shared, l: usize, what: What) { now.borrow_mut().turns += 1; if let Some(p) = &mut self.on[l] { let out = p.step(clock(l), what); if let Some(n) = &mut self.parts { *n += out.iter().filter(|t| p.show(&t.1).starts_with("Block(")).count() as u32 } if self.trace && *sim_os::TALK { for t in &out { println!("      {l} says {}", p.show(&t.1)) } } now.borrow_mut().net.say(l, clock(l), out, p.waiting()); let e = p.state().error; if e != self.said[l] { if self.trace { println!("    laptop {l}: {e:?}") } if e.is_some() { self.failed[l] = true } self.said[l] = e } } }
    fn start(&mut self, now: &Shared, l: usize) { self.on[l] = Some(Program::new(l, self.trial)); now.borrow_mut().net.start(l, clock(l)) }
    /// Does whatever can be done now. `false`: nothing.
    fn turn(&mut self, now: &Shared, trace: bool) -> bool {
        for l in 0..2 {
            let kill = now.borrow_mut().kill[l].take();
            let Some(op) = kill else { continue };
            now.borrow_mut().judge.stops(l);
            let program = self.on[l].take();
            now.borrow_mut().net.stop(l, matches!(op, Power { .. }));
            match op {
                Restart { .. } => if let Some(p) = program { now.borrow_mut().judge.opened[l] = false; if let Err(e) = p.close() { if trace { println!("    laptop {l}: {e}") } } },
                _ => if let Some(p) = program { p.kill() },
            }
            if let Kill { .. } = op { computer(l, |c, _| c.off = false) }
            if let Power { names, blocks, .. } = op {
                let mut n = now.borrow_mut();
                n.untouched(true);
                n.held.retain(|h| h.0 != l);
                n.running.retain(|c| c.l != l);
                // Syncia cannot see what the cut did to a file that is shut to it.
                let shut = || -> Vec<String> { computer(l, |c, _| own(c).into_keys().filter(|p| p.match_indices('/').map(|m| m.0).chain([p.len()]).any(|end| c.find(TOP, format!("{}/{}", if c.find(TOP, AWAY.as_bytes(), true).is_ok() { AWAY } else { ROOT }, &p[..end]).as_bytes(), true).is_ok_and(|x| c.node(x).mode == 0))).collect()) };
                n.judge.unseen(l, shut());
                // Nor to one that the list hides.
                let listed: Vec<String> = computer(l, |c, _| own(c)).into_keys().filter(|p| n.judge.lists.iter().any(|line| crate::judge::hides(line, p))).collect();
                n.judge.unseen(l, listed);
                let aside = computer(l, |c, _| linked(c).and_then(|n| c.path(n)).and_then(|p| Some(String::from_utf8_lossy(p.strip_prefix(format!("/{ROOT}/").as_bytes())?).into_owned()))).unwrap_or(n.aside[l].into());
                let behind = || -> Vec<String> { if aside.is_empty() { return vec![] } computer(l, |c, _| files(c, "home/aside")).into_keys().map(|p| if p.is_empty() { aside.clone() } else { format!("{aside}/{p}") }).collect() };
                n.judge.unseen(l, behind());
                let (was, before, after) = computer(l, |c, _| {
                    let (was, before) = (everywhere(c), own(c));
                    cut(c, names, blocks);
                    c.off = false;
                    (was, before, own(c))
                });
                git::unlock(l);
                git::cut(l);
                n.untouched(false);
                n.judge.unseen(l, behind());
                n.judge.unseen(l, shut());
                let (own, left) = left_on(l);
                if trace { computer(l, |c, _| println!("    after the cut: {:?} {:?}", files(c, ROOT), files(c, BESIDE))) }
                let calm = std::mem::take(&mut n.calm);
                n.judge.power(l, &before, &after, &own, &left, calm);
                self.cut[l].get_or_insert(was);
            }
            self.start(now, l);
            return true;
        }
        for l in 0..2 {
            { let mut n = now.borrow_mut(); if n.asleep[l].is_some_and(|t| t <= real()) { n.asleep[l] = None; n.net.wires.borrow_mut().awake[l] = true } if n.asleep[l].is_some() { continue } }
            kernel::run_background(l);
            if self.on[l].is_none() { self.start(now, l); return true }
            if self.on[l].as_ref().is_some_and(|p| p.open()) { now.borrow_mut().judge.opened[l] = true; if let Some(mut was) = self.cut[l].take() { if git::moving(l) { was.retain(|t| !git::known(t)) } let (own, left) = left_on(l); if trace { println!("    after the repair: {own:?}") } now.borrow_mut().judge.repaired(l, &was, &own, &left) } }
        }
        for l in 0..2 { if std::mem::take(&mut self.failed[l]) { now.borrow_mut().judge.stops(l) } }
        let awake = { let mut n = now.borrow_mut(); let some = n.net.flow(real(), [clock(0), clock(1)]); if some { return true } [0, 1].map(|l| n.asleep[l].is_none()) };
        for l in (0..2).filter(|&l| awake[l]) { if std::mem::take(&mut now.borrow_mut().delete[l]) {
            // Up to the last day that the person was shown.
            let Some(day) = self.on[l].as_ref().and_then(|p| p.state().old.0.last().map(|d| d.0.clone())) else { continue };
            let old = |p: &str| p.strip_prefix("history/").is_some_and(|p| p.get(..10).is_some_and(|d| d <= day.as_str()));
            let (goes, stays) = computer(l, |c, _| (files_if(c, BESIDE, old).into_values().collect::<BTreeSet<_>>(), [ROOT, AWAY, OTHER, "home/aside"].iter().flat_map(|t| files(c, t).into_values()).chain(files_if(c, BESIDE, |p| !old(p) && ["history/", "work/", "large/"].iter().any(|d| p.starts_with(d))).into_values()).collect::<BTreeSet<_>>()));
            let here: BTreeSet<String> = goes.difference(&stays).cloned().collect();
            let there = computer(1 - l, |c, _| everywhere(c));
            now.borrow_mut().judge.delete(l, &computer(l, |c, _| files(c, ROOT)), &goes, &here, &here.difference(&there).cloned().collect());
            self.step(now, l, What::DeleteOld(day));
            return true
        } }
        for l in (0..2).filter(|&l| awake[l]) { let news = now.borrow_mut().net.news(l, clock(l)); if let Some(news) = news { self.step(now, l, match news { News::Up(n) => What::Up(n), News::Down => What::Down, News::Peer(m) => What::Peer(m) }); return true } }
        for l in (0..2).filter(|&l| awake[l]) { if self.on[l].as_ref().is_some_and(|p| p.changed()) { self.step(now, l, What::Changed); return true } }
        for l in (0..2).filter(|&l| awake[l]) { if self.on[l].as_ref().and_then(|p| p.next()).is_some_and(|t| t <= clock(l)) { if self.trace && *sim_os::CALLS { println!("      {:?} tick {l}, due {:?}", clock(l), self.on[l].as_ref().unwrap().next()) } self.step(now, l, What::Tick); return true } }
        false
    }
    /// When something is due.
    fn next(&self, now: &Shared) -> Option<Duration> {
        let n = now.borrow();
        let (wires, hubs) = n.net.next();
        let mine = (0..2).filter_map(|l| match n.asleep[l] { Some(t) => Some(t), None => [self.on[l].as_ref().and_then(|p| p.next()), hubs[l]].into_iter().flatten().min().map(|t| t + (real() - clock(l))) });
        wires.into_iter().chain(mine).min()
    }
    fn wait(&self, now: &Shared, until: Duration) {
        let step = until.saturating_sub(real()).as_nanos() as i64;
        world(|w| w.now += step);
        for l in 0..2 { if now.borrow().asleep[l].is_some() { computer(l, |c, _| if !c.windows { c.slept += step }) } }
    }
    /// Until nothing happens for `quiet`, at most until `limit`. `true`: it became quiet.
    fn done(&self) -> bool { self.on.iter().all(|p| p.as_ref().is_some_and(|p| p.state().done)) }
    /// Both say that all is synced: from this moment on it must be true, also for a power cut in the next one.
    fn says_done(&mut self, now: &Shared) {
        let done = self.done();
        if done && !self.done { let mut n = now.borrow_mut(); let all = [0, 1].map(|l| computer(l, |c, _| (files(c, ROOT), everywhere(c)))); if n.held.is_empty() { for l in 0..2 { n.judge.seen(l, &all[l].0) } } n.judge.done([&all[0].1, &all[1].1]) }
        self.done = done
    }
    fn until(&mut self, now: &Shared, trace: bool, quiet: Duration, limit: Duration) -> bool {
        let mut last = real();
        loop {
            self.turns += 1;
            if self.turns > 200_000 { now.borrow_mut().endless = true }
            if now.borrow().endless { return true }
            if self.turn(now, trace) { self.says_done(now); last = real(); if last > limit { return false } continue }
            let next = self.next(now).unwrap_or(Duration::MAX).max(real());
            let end = last + quiet;
            if next >= end { self.wait(now, end); return true }
            if next > limit { self.wait(now, limit + Duration::from_nanos(1)); return true }
            self.wait(now, next)
        }
    }
}

/// What Windows cannot have: a link, and two names that differ only in case. Nothing of it may be lost, and all else goes on.
/// Syncia says that a file, which a list hides, is in the way of another one that git tracks. A person moves it out of the way.
fn clear(now: &Shared, all: &Laptops) {
    for l in 0..2 {
        let Some(p) = &all.on[l] else { continue };
        for (dir, name) in git::REPOS.into_iter().chain([git::TREE]).flat_map(|d| ["a", "b", "d/c"].map(|n| (d, n))) {
            if !now.borrow().judge.lists.is_empty() && p.why().contains(&format!("({dir}/.git, Some(\"{name} is here too,")) { now.borrow_mut().happen(Delete { l, p: format!("{dir}/{name}").leak() }) }
        }
    }
}
fn impossible() -> BTreeSet<String> {
    let windows = [0, 1].map(|l| computer(l, |c, _| c.windows));
    // Nor can anybody have a file and a folder of the same name, if a person made one here and the other there.
    // The file that an editor leaves behind keeps its folder: Syncia never deletes what it does not sync.
    let all: BTreeSet<String> = (0..2).flat_map(|l| computer(l, |c, _| files_if(c, ROOT, |_| true)).into_keys()).collect();
    let both: BTreeSet<String> = all.iter().filter(|p| all.iter().any(|q| q.strip_prefix(p.as_str()).or(p.strip_prefix(q.as_str())).is_some_and(|r| r.starts_with('/')))).cloned().collect();
    // Nor can a repository come where a person has made files of their own that are not in one.
    let both: BTreeSet<String> = both.into_iter().chain((0..2).flat_map(|l| computer(l, |c, _| git::REPOS.into_iter().filter(|r| c.find(TOP, full(r).as_bytes(), true).is_ok() && c.find(TOP, full(&format!("{r}/.git/HEAD")).as_bytes(), true).is_err()).map(|r| format!("{r}/.git")).chain(Some("w/.git".to_string()).filter(|_| c.find(TOP, full(git::TREE).as_bytes(), true).is_ok() && !git::here(c))).collect::<Vec<_>>()))).collect();
    let both: BTreeSet<String> = both.into_iter().chain(git::crossed()).collect();
    if windows == [false; 2] { return both }
    let mut out: BTreeSet<String> = (0..2).flat_map(|l| computer(l, |c, _| files(c, ROOT).into_keys().filter(|p| c.find(TOP, full(p).as_bytes(), false).is_ok_and(|n| matches!(c.node(n).what, kernel::What::Link(_)))).collect::<Vec<_>>())).collect();
    out.extend(both);
    fn tops(p: &str) -> impl Iterator<Item = &str> { p.match_indices('/').map(|m| m.0).chain([p.len()]).map(move |n| &p[..n]) }
    let names: BTreeSet<&str> = all.iter().flat_map(|p| tops(p)).collect();
    out.extend(all.iter().filter(|p| tops(p).any(|t| names.iter().any(|n| *n != t && n.to_lowercase() == t.to_lowercase()))).cloned());
    out
}
/// The end of a trial. The copy is as the real folder, or it is said why not; and two days later both know of two good comparisons.
fn trial(now: &Shared, all: &mut Laptops, trace: bool) -> Result<(), String> {
    let days = |all: &mut Laptops, hours: u64| { now.borrow_mut().calls = 0; all.turns = 0; all.until(now, trace, Duration::from_secs(3600 * hours), real() + Duration::from_secs(3600 * hours)); };
    days(all, 1);
    let first = all.on[1].as_ref().and_then(|p| p.state().report).map_or(0, |r| r.time);
    days(all, 60);
    if now.borrow().endless { return Ok(()) }
    // The last one may be on its way just now.
    let reports: Vec<_> = all.on.iter().flatten().map(|p| p.state().report.map(|r| r.time)).collect();
    if reports.windows(2).any(|r| r[0] != r[1]) { days(all, 1) }
    let f = [0, 1].map(|l| computer(l, |c, _| files(c, ROOT)));
    let states: Vec<_> = all.on.iter().flatten().map(|p| p.state()).collect();
    if trace { println!("  real: {:?}\n  copy: {:?}\n  {states:?}", f[0], f[1]) }
    let told: BTreeSet<Vec<u8>> = states.iter().flat_map(|s| s.questions.iter().chain(&s.denied).chain(s.report.iter().flat_map(|r| &r.differ))).cloned().collect();
    let (odd, lists) = (impossible(), now.borrow().judge.lists.clone());
    let all_paths: BTreeSet<&String> = f[0].keys().chain(f[1].keys()).collect();
    for p in all_paths { if f[0].get(p) != f[1].get(p) && !odd.contains(p) && !lists.iter().any(|line| crate::judge::hides(line, p)) && !told.iter().any(|t| p.as_bytes().starts_with(t) || t.starts_with(p.as_bytes())) { return Err(format!("SILENT: {p} is {:?}, and in the copy {:?}, and nobody says so", f[0].get(p), f[1].get(p))) } }
    match (&states[0].report, &states[1].report) {
        (Some(a), Some(b)) if a == b && a.time > first && (!a.differ.is_empty() || a.clean > 0) => {}
        (a, b) => return Err(format!("REPORT: {a:?} and {b:?}, the first at {first}")),
    }
    // Syncia missed something, and it was a lie to say that all is well. Only a power cut is a reason: what it damages in the real folder
    // is not Syncia's to flush, nor to repair.
    if now.borrow().judge.went[0] { return Ok(()) }
    if let Some(p) = states[1].report.as_ref().and_then(|r| r.differ.first()) { return Err(format!("MISSED: {:?}", String::from_utf8_lossy(p))) }
    Ok(())
}
fn drive(now: &Shared, case: &Case, trace: bool) -> Result<(), String> {
    let windows = case.windows;
    crate::program::BATTERY.set(std::env::var("NOCOMPARE").is_ok());
    let mut all = Laptops { trial: case.trial, parts: None, on: [None, None], said: [None, None], failed: [false; 2], trace, turns: 0, done: false, cut: [None, None] };

    // What a person does while all is quiet comes one after the other.
    while !now.borrow().endless {
        // All that was seen to finish within three seconds without news, and what waits for a quiet moment comes then.
        let rest = std::mem::take(&mut now.borrow_mut().rest).max(5) as u64;
        // A day may have more calls than a case that hangs.
        for _ in 0..rest / 3600 { now.borrow_mut().calls = 0; all.turns = 0; all.until(now, trace, Duration::from_secs(3600), real() + Duration::from_secs(3600)); }
        all.until(now, trace, Duration::from_secs(rest.min(600)), real() + Duration::from_secs(600));
        let done = all.done();
        { let mut n = now.borrow_mut(); n.calm = done && (0..2).all(|l| !computer(l, |c, _| c.late)) && n.held.is_empty() && !n.judge.shut && n.waits.is_empty() && n.asleep == [None, None]; }
        // Access denied, or in use: one such file waits, and Syncia goes on with the others.
        for l in 0..2 { if let Some(e) = &all.said[l] { if (if windows[l] { ["(os error 5)", "(os error 32)"] } else { ["(os error 13)", "(os error 11)"] }).iter().any(|c| e.contains(c)) { return Err(format!("STOPPED: one file cannot be read on laptop {l}, and nothing is synced: {e:?}")) } } }
        for l in 0..2 { if computer(l, |c, _| c.find(TOP, ROOT.as_bytes(), true).is_err()) { if let Some(e) = &all.said[l] { if !now.borrow().judge.wiped && !e.contains(" is not there") && ["(os error 2)", "(os error 3)"].iter().any(|c| e.contains(c)) { return Err(format!("UNCLEAR: the folder is gone, and Syncia says {e:?}")) } } } }
        // It could not look into a repository just now, and says so: what a person did there is not known yet.
        let unread = all.on.iter().flatten().any(|p| p.state().denied.iter().any(|d| d.ends_with(b"/.git")));
        let mut n = now.borrow_mut();
        if !n.running.is_empty() && n.asleep == [None, None] { while !n.running.is_empty() { n.git(0); } continue }
        for l in 0..2 { let f = computer(l, |c, _| own(c)); if n.held.is_empty() && n.kill[l].is_none() { n.judge.quiet(l, &f, done && !unread); n.judge.unsure[l] = all.said[l].is_some() } }
        if done { let left = [0, 1].map(|l| computer(l, |c, _| everywhere(c))); n.judge.done([&left[0], &left[1]]) }
        if n.steps.is_empty() && n.kill.iter().all(|k| k.is_none()) { break }
        n.left = 0;
        n.due();
        // The rest of a save takes a while.
        world(|w| w.now += 50_000_000)
    }
    // Everything works again, and there is time.
    let late;
    {
        let mut n = now.borrow_mut();
        n.quiet = true;
        n.fail = [false; 2];
        n.asleep = [None, None];
        while !n.running.is_empty() { n.git(0); }
        late = !n.held.is_empty();
        n.untouched(true);
        for l in 0..2 { while n.held.iter().any(|h| h.0 == l) { n.happen(Close { l }) } n.happen(Room { l }); computer(l, |c, now| { let shut: Vec<u64> = c.nodes.iter().filter(|x| x.1.mode == 0).map(|x| *x.0).collect(); for s in shut { let m = if c.dir(s).is_ok() { 0o755 } else { 0o644 }; c.own(s, true, now); c.rights(s, m, now).unwrap() } }); n.untouched(false); n.happen(Front { l }); n.happen(Back { l }); n.happen(Tell { l }); git::unlock(l) }
        n.untouched(false);
        for op in std::mem::take(&mut n.waits) { n.happen(op) }
        // A firewall and a slow network may stay as they are.
        let mut w = n.net.wires.borrow_mut();
        (w.awake, w.down, w.mute) = ([true; 2], false, false)
    }
    if case.trial { return trial(now, &mut all, trace) }
    let end = real() + Duration::from_secs(1800);
    let ready = |all: &Laptops| { let questions: Vec<Vec<u8>> = all.on.iter().flatten().flat_map(|p| p.state().questions).collect(); all.on.iter().flatten().all(|p| { let s = p.state(); s.denied.iter().all(|d| s.questions.iter().chain(&questions).any(|q| q.starts_with(d) || d.starts_with(q) || git::waits(d, q))) && (s.done || !s.questions.is_empty() && (s.waits == 0 || s.questions.iter().any(|q| q.ends_with(b"/.git")) || all.on.iter().flatten().any(|p| !p.state().denied.is_empty()) || s.questions.iter().any(|q| q == LIST.as_bytes()))) }) };
    while !all.until(now, trace, Duration::from_secs(100), end) || !ready(&all) { clear(now, &all); if now.borrow().endless { return Ok(()) } if real() > end { if !impossible().is_empty() { break } let why: Vec<_> = all.on.iter().flatten().map(|p| p.state()).map(|s| (s.done, s.questions.len(), s.denied.len(), s.error)).collect(); if trace { println!("  {:?}", all.on.iter().flatten().map(|p| p.why()).collect::<Vec<_>>()) } return Err(format!("NEVER DONE: (done, questions, denied, error) {why:?}")) } }
    all.until(now, trace, Duration::from_secs(100), real() + Duration::from_secs(300));
    let f = [0, 1].map(|l| computer(l, |c, _| files(c, ROOT)));
    let left = [0, 1].map(|l| computer(l, |c, _| everywhere(c)));
    for l in 0..2 { if computer(l, |c, _| c.find(TOP, format!("{BESIDE}/records.broken").as_bytes(), false).is_ok()) { return Err(format!("BROKEN: laptop {l} no longer trusts its database")) } }
    let mut odd = impossible();
    // A link that both have, and only one of them has the folder behind it.
    for l in 0..2 { if let Some(at) = computer(l, |c, _| linked(c).and_then(|n| c.path(n))) { if computer(1 - l, |c, _| c.find(TOP, &at[1..], false).is_ok_and(|n| matches!(c.node(n).what, kernel::What::Link(_)))) { let at = String::from_utf8_lossy(&at).replacen(&format!("/{ROOT}/"), "", 1) + "/"; odd.extend(f[l].keys().filter(|p| p.starts_with(&at)).cloned()) } } }
    let states: Vec<_> = all.on.iter().flatten().map(|p| p.state()).collect();
    if trace { println!("  laptop 0: {:?}\n  laptop 1: {:?}", f[0], f[1]) }
    if trace && std::env::var("FILES").is_ok() { for l in 0..2 { println!("  all on laptop {l}:"); computer(l, |c, _| for (p, t) in files_if(c, "home", |p| !p.contains("records")) { println!("    {p}: {:?}", t.chars().take(50).collect::<String>()) }) } }
    let asked: BTreeSet<String> = states.iter().flat_map(|s| &s.questions).map(|q| String::from_utf8_lossy(q).into_owned()).collect();
    now.borrow_mut().judge.questions |= !asked.is_empty();
    if trace && !asked.is_empty() { println!("  questions: {asked:?}") }
    if let Some(d) = states.iter().flat_map(|s| &s.denied).find(|d| !odd.contains(&*String::from_utf8_lossy(d)) && !asked.iter().any(|q| q.as_bytes().starts_with(d) || d.starts_with(q.as_bytes()) || git::waits(d, q.as_bytes()))) { return Err(format!("STILL DENIED: {}", String::from_utf8_lossy(d))) }
    for l in 0..2 { git::check(l)? }
    now.borrow().judge.check([&f[0], &f[1]], [&left[0], &left[1]], &asked, &odd)?;
    let programs = [0, 1].map(|l| computer(l, |c, _| f[l].keys().filter(|p| c.find(TOP, full(p).as_bytes(), false).is_ok_and(|n| matches!(c.node(n).what, kernel::What::File(_)) && c.node(n).mode & 0o100 != 0)).cloned().collect::<BTreeSet<_>>()));
    if (0..2).all(|l| computer(l, |c, _| !c.windows)) { if let Some(p) = programs[0].symmetric_difference(&programs[1]).find(|p| !asked.contains(*p)) { if !now.borrow().judge.hidden([&f[0], &f[1]], p, false) { return Err(format!("RIGHTS: {p} may be run on one laptop only")) } } }
    // From now on nothing happens, so Syncia has almost nothing to do.
    let calls = now.borrow().calls;
    let hours = 3;
    // All files are compared once an hour here, and once a week in the real program. What has begun may end first.
    crate::program::BATTERY.set(true);
    all.until(now, trace, Duration::from_secs(1200), real() + Duration::from_secs(1200));
    let calls = calls.max(now.borrow().calls);
    all.parts = Some(0);
    all.until(now, trace, Duration::from_secs(3600 * hours), real() + Duration::from_secs(3600 * hours));
    let calls = now.borrow().calls - calls;
    if let Some(n @ 3..) = all.parts.take() { return Err(format!("BUSY: {n} parts of large files sent in {hours} hours without any change")) }
    // Unless something waits for a file that is in use or cannot be read, or for an answer about the list.
    let most = if !odd.is_empty() || states.iter().flat_map(|s| &s.denied).any(|d| now.borrow().judge.listed(&String::from_utf8_lossy(d))) { 20_000 } else if states.iter().all(|s| s.waits == 0 && s.denied.is_empty() && s.error.is_none()) { 100 } else if f.iter().any(|f| f.keys().any(|p| p.ends_with("/.git"))) { 10_000 } else { 5000 };
    if calls > most * hours { return Err(format!("BUSY: {calls} calls in {hours} hours without any change")) }
    // The space that the old versions take is known, also after some were deleted.
    for l in 0..2 { let Some(p) = &all.on[l] else { continue }; let says = p.state().old; let says = says.1 + says.0.iter().map(|d| d.1).sum::<u64>(); let is = computer(l, |c, _| space(c)); if says != is { return Err(format!("MEASURED: the old versions of laptop {l} take {is} bytes, and Syncia says {says}")) } }
    // A person answers, and then both are the same.
    if !asked.is_empty() && odd.is_empty() && !git::half() {
        // An answer about the list can bring up other questions.
        let end = real() + Duration::from_secs(9000);
        let finished = |all: &Laptops| all.on.iter().flatten().all(|p| p.state().done);
        // One about a repository can bring up another one about its branches.
        let (mut times, git) = (0, asked.iter().any(|p| p.contains("/.git")));
        while !finished(&all) {
            // Answered, and one laptop still has a file where the other one has a folder. Both say that these cannot be put in place.
            let denied: Vec<Vec<Vec<u8>>> = all.on.iter().flatten().map(|p| p.state().denied).collect();
            if all.on.iter().flatten().all(|p| p.state().questions.is_empty()) && denied.iter().flatten().any(|p| denied.iter().flatten().any(|q| q.strip_prefix(&p[..]).is_some_and(|r| r.starts_with(b"/")))) { return Ok(()) }
            times += 1;
            // A program that had the old file open saved into it just before, and Syncia asks again with that version.
            if times > if git { 4 } else { 1 + late as usize } && now.borrow().judge.lists.is_empty() && !now.borrow().judge.wiped { return Err("UNHEARD: a person answered, and the question is still there".into()) }
            all.step(now, 0, What::Answer(Keep::Mine));
            // The repository goes, and a worktree that only one laptop has is left: Syncia says so, and a person deletes it.
            for l in 0..2 { let denied = all.on[l].as_ref().map_or(vec![], |p| p.state().denied); if times > 2 && git::REPOS.iter().any(|r| denied.iter().any(|d| *d == format!("{r}/.git").as_bytes()) && computer(1 - l, |c, _| c.find(TOP, full(r).as_bytes(), true).is_err())) { now.borrow_mut().happen(DeleteDir { l, p: git::TREE }) } }
            clear(now, &all);
            all.until(now, trace, Duration::from_secs(100), end); if now.borrow().endless { return Ok(()) } if real() > end { return Err("NOT DONE after the answers".into()) }
        }
        let g = [0, 1].map(|l| computer(l, |c, _| files(c, ROOT)));
        let shown = |l: usize| -> Files { g[l].iter().filter(|(p, _)| !now.borrow().judge.hidden([&g[0], &g[1]], p, false)).map(|(p, t)| (p.clone(), t.clone())).collect() };
        if shown(0) != shown(1) { return Err(format!("DIFFERENT after the answers: {:?} and {:?}", g[0], g[1])) }
        for l in 0..2 { git::check(l)? }
        // A file that a list hid is no part of the question. If git tracks it from now on, it counts as an edit.
        let hid = |p: &str| p.ends_with("/.git") && now.borrow().judge.listed(p);
        for p in &asked { if g[0].get(p) != f[0].get(p) && !hid(p) && !matches!((f[0].get(p), g[0].get(p)), (Some(a), Some(b)) if git::within(a, b) || git::after(b, a)) { return Err(format!("WRONG ANSWER: {p} is {:?}, not {:?}", g[0].get(p), f[0].get(p))) } }
    }
    for p in all.on { p.unwrap().close().map_err(|e| format!("END: {e}"))? }
    Ok(())
}
