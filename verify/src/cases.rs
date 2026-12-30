//! Kept counterexamples: each must pass on the correct protocol, and still catch the mistake it was made for.
use crate::{events::{self, Event}, mutations};
use std::fs;
pub fn known(name: &str) -> &'static str { if name == "correct" { "" } else { mutations::ALL.iter().map(|m| m.0).find(|m| *m == name).unwrap_or_else(|| Box::leak(name.to_string().into_boxed_str())) } }
/// The events of every case.
pub fn all(dir: &str) -> Vec<Vec<Event>> { named(dir, |_| true) }
/// Without those that were kept later than the first hundred: a search that starts from these stays the same when a case is added.
pub fn first(dir: &str) -> Vec<Vec<Event>> { named(dir, |n| n.strip_prefix("correct-").is_none_or(|n| n.len() < 7)) }
fn named(dir: &str, which: impl Fn(&str) -> bool) -> Vec<Vec<Event>> { let mut f: Vec<_> = fs::read_dir(dir).map(|d| d.map(|f| f.unwrap().path()).filter(|f| which(f.file_name().unwrap().to_str().unwrap())).collect()).unwrap_or_default(); f.sort(); f.iter().map(|f| fs::read_to_string(f).unwrap().lines().filter(|l| !l.is_empty() && !l.starts_with('#')).map(|l| l.parse().unwrap()).collect()).collect() }
pub fn replay(dir: &str) -> bool {
    let mut ok = true; let mut n = 0; for f in fs::read_dir(dir).unwrap() { let f = f.unwrap().path(); let s = fs::read_to_string(&f).unwrap(); let e: Vec<Event> = s.lines().filter(|l| !l.is_empty() && !l.starts_with('#')).map(|l| l.parse().unwrap()).collect(); n += 1;
        if let Some(why) = events::run("", &e) { println!("{}: {why}", f.display()); ok = false }
        let bug = s.lines().next().unwrap().trim_start_matches("# mistake: "); if bug != "correct" && (-4..=4).all(|by| events::run(known(bug.trim()), &shifted(&e, by)).is_none()) { println!("{}: no longer shows the mistake \"{bug}\"", f.display()); ok = false } }
    println!("{n} kept counterexamples: {}", if ok { "all pass, and each still catches its mistake" } else { "FAILED" }); ok
}
/// The same events with every fault at every other step, until the mistake shows again. For after a change that moved many steps.
pub fn refit(bug: &'static str, e: &[Event], i: usize, n: usize) -> Option<Vec<Event>> {
    let spots: Vec<(usize, usize)> = e.iter().enumerate().flat_map(|(a, x)| match x { Event::Sync(f) => (0..2).filter(|&b| f[b].is_some()).map(|b| (a, b)).collect(), _ => vec![] }).collect();
    let steps = match spots.len() { 0..=2 => 60, 3 => 50, _ => 20 }; let all = (steps as u64).pow(spots.len().min(5) as u32); let mut e = e.to_vec();
    for k in (i as u64..all).step_by(n) { let mut k = k; for &(a, b) in spots.iter().take(5) { if let Event::Sync(f) = &mut e[a] { f[b] = f[b].map(|x| ((k % steps) as u32, x.1)) } k /= steps; } if events::run(bug, &e).is_some() && events::run("", &e).is_none() { return Some(e) } }
    None
}
/// Operations are counted, so a new step in the protocol moves the place of a fault; the same case a few steps on is still the same case.
fn shifted(e: &[Event], by: i64) -> Vec<Event> { e.iter().map(|e| match e { Event::Sync(f) => Event::Sync(f.map(|f| f.map(|(k, x)| ((k as i64 + by).max(0) as u32, x)))), e => *e }).collect() }
