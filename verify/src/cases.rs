//! Kept counterexamples: each must pass on the correct protocol, and still catch the mistake it was made for.
use crate::{events::{self, Event}, mutations};
use std::fs;
pub fn known(name: &str) -> &'static str { if name == "correct" { "" } else { mutations::ALL.iter().map(|m| m.0).find(|m| *m == name).unwrap_or_else(|| Box::leak(name.to_string().into_boxed_str())) } }
pub fn replay(dir: &str) -> bool {
    let mut ok = true; let mut n = 0; for f in fs::read_dir(dir).unwrap() { let f = f.unwrap().path(); let s = fs::read_to_string(&f).unwrap(); let e: Vec<Event> = s.lines().filter(|l| !l.is_empty() && !l.starts_with('#')).map(|l| l.parse().unwrap()).collect(); n += 1;
        if let Some(why) = events::run("", &e) { println!("{}: {why}", f.display()); ok = false }
        let bug = s.lines().next().unwrap().trim_start_matches("# mistake: "); if bug != "correct" && events::run(known(bug.trim()), &e).is_none() { println!("{}: no longer shows the mistake \"{bug}\"", f.display()); ok = false } }
    println!("{n} kept counterexamples: {}", if ok { "all pass, and each still catches its mistake" } else { "FAILED" }); ok
}
