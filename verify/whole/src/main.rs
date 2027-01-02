//! `whole random SECONDS [SEED]`: random cases on all processors; what it finds goes to the folder for temporary files.
//! `whole trial SECONDS SEED`: random cases of a trial, where nothing may ever touch the real folder.
//! `whole repos SECONDS SEED`: random cases with a repository of git.
//! `whole trees SECONDS SEED`: the same with a worktree.
//! `whole every`: small stories with one fault, at every single call.
//! `whole others [SECONDS]`: the same stories, and at every single call a person, a program or the network does something.
//! `whole twice SECONDS SEED`: a second fault soon after each of those of `every`, in random order.
//! `whole commits I/N SECONDS`: small stories with a repository, and one fault at every single call: part I of N, each in an order that mixes them.
//! `whole find SECONDS`: until the first one, first at random, then part of `every` for five times as long.
//! `whole cases`: all kept ones. `whole case FILE`: one, step by step; with TALK=1 also the messages, with CALLS=1 every call.
#[path = "../../../app/src/hub.rs"]
#[allow(dead_code)]
mod hub;
mod git;
mod judge;
mod net;
mod program;
mod search;
mod world;
use std::{collections::BTreeMap, sync::{atomic::{AtomicU64, Ordering}, Mutex}, time::{Duration, Instant}};
#[global_allocator] static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::panic::set_hook(Box::new(|p| if std::env::var("CALLS").is_ok() || p.location().is_none_or(|l| !l.file().contains("local/src")) { println!("{p}") }));
    search::watch();
    let bad = match args.iter().map(|s| s.as_str()).collect::<Vec<_>>()[..] {
        ["find", seconds] => { let s = seconds.parse().unwrap(); if random(s, 7, 1) == 1 { 1 } else { every(false, 4 * s, 1, (0, 1), 0) | every(true, 4 * s, 1, (0, 1), 1) } }
        ["near"] => near(u32::MAX),
        ["near", most] => near(most.parse().unwrap()),
        ["every"] => every(false, u64::MAX, u32::MAX, (0, 1), 0),
        ["others"] => every(true, u64::MAX, u32::MAX, (0, 1), 0),
        // `2/8`: the third of eight parts, for several machines.
        [what, part] if matches!(what, "every" | "others") && part.contains('/') => { let (i, of) = part.split_once('/').unwrap(); every(what == "others", u64::MAX, u32::MAX, (i.parse().unwrap(), of.parse().unwrap()), 0) }
        // With another number the ticks of the clock fall elsewhere.
        ["others", part, tick] => { let (i, of) = part.split_once('/').unwrap(); every(true, u64::MAX, u32::MAX, (i.parse().unwrap(), of.parse().unwrap()), tick.parse().unwrap()) }
        ["others", seconds] => every(true, seconds.parse().unwrap(), u32::MAX, (0, 1), 0),
        // The same with repositories: each fault before each call.
        ["commits", part, seconds] => {
            let [i, of, seconds] = [part.split_once('/').unwrap().0, part.split_once('/').unwrap().1, seconds].map(|x| x.parse::<u64>().unwrap());
            let cases: Vec<world::Case> = std::thread::scope(|s| search::repo_stories().into_iter().map(|one| s.spawn(|| search::every_of(vec![one], false, 0).0)).collect::<Vec<_>>().into_iter().flat_map(|h| h.join().unwrap()).collect());
            let (len, start) = (cases.len() as u64, Instant::now()); println!("{len} cases");
            all("commits", u32::MAX, |n| { let n = i + n * of; (n < len && start.elapsed().as_secs() < seconds).then(|| cases[(n * 7919 % len) as usize].clone()) })
        }
        ["alike", seconds, seed] => alike(seconds.parse().unwrap(), seed.parse().unwrap()),
        ["twice", seconds, seed] => twice(seconds.parse().unwrap(), seed.parse().unwrap()),
        ["random", seconds] => random(seconds.parse().unwrap(), 0, u32::MAX),
        ["random", seconds, seed] => random(seconds.parse().unwrap(), seed.parse().unwrap(), u32::MAX),
        ["trial", seconds, seed] => { let (start, s, seed) = (Instant::now(), seconds.parse().unwrap(), seed.parse::<u64>().unwrap()); all(&format!("trial-{seed}"), u32::MAX, |n| (start.elapsed() < Duration::from_secs(s)).then(|| search::trial((seed << 32) + n))) }
        ["repos", seconds, seed] => { let (start, s, seed) = (Instant::now(), seconds.parse().unwrap(), seed.parse::<u64>().unwrap()); all(&format!("repos-{seed}"), u32::MAX, |n| (start.elapsed() < Duration::from_secs(s)).then(|| search::repos((seed << 32) + n))) }
        ["trees", seconds, seed] => { let (start, s, seed) = (Instant::now(), seconds.parse().unwrap(), seed.parse::<u64>().unwrap()); all(&format!("trees-{seed}"), u32::MAX, |n| (start.elapsed() < Duration::from_secs(s)).then(|| search::trees((seed << 32) + n))) }
        ["cases"] => {
            let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/cases");
            let (mut n, mut bad) = (0, 0);
            for f in std::fs::read_dir(dir).unwrap() { let f = f.unwrap().path(); n += 1; if let Err(e) = search::attempt(&read(&f)) { println!("{}: {e}", f.display()); bad += 1 } }
            println!("{n} kept cases, {bad} go wrong");
            (bad > 0) as i32
        }
        ["case", file] => { let case = read(file.as_ref()); println!("{:?}", case.windows.map(|w| if w { "Windows" } else { "Linux" })); match world::run(&case, true) { Ok(o) => { println!("ok: {} calls, {} s", o.calls, o.seconds); 0 } Err(e) => { println!("{e}"); 1 } } }
        _ => { println!("random SECONDS [SEED] | every | commits I/N SECONDS | others [SECONDS] | twice SECONDS SEED | find SECONDS | cases | case FILE"); 2 }
    };
    std::process::exit(bad)
}
fn read(at: &std::path::Path) -> world::Case { ron::from_str(Box::leak(std::fs::read_to_string(at).unwrap().into_boxed_str())).unwrap() }
fn random(seconds: u64, first: u64, most: u32) -> i32 {
    let start = Instant::now();
    all(&format!("{first}"), most, |n| (start.elapsed() < Duration::from_secs(seconds)).then(|| search::random((first << 32) + n)))
}
fn every(others: bool, seconds: u64, most: u32, (part, of): (u64, u64), tick: u64) -> i32 {
    let start = Instant::now();
    let cases = search::every(others, 0).0;
    println!("{} cases", cases.len());
    let len = cases.len() as u64;
    // Not one story after the other: 7919 is prime, so each comes once.
    all(if others { "others" } else { "every" }, most, |n| { let n = part + n * of; (n < len && start.elapsed().as_secs() < seconds).then(|| { let mut case = cases[(n * 7919 % len) as usize].clone(); if tick > 0 { case.seed += 2 * ((n + tick) * 131 % 400) } case }) })
}
/// The kept cases, with each step a few calls earlier or later: the calls change with the code, and the case with them.
fn near(most: u32) -> i32 {
    let mut cases = vec![];
    for f in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/cases")).unwrap() {
        let case = read(&f.unwrap().path());
        for i in 0..case.steps.len() { if case.steps[i].0 != u32::MAX { for by in -60..=60 {
            let at = case.steps[i].0 as i64 + by;
            if at >= 0 { let mut c = case.clone(); c.steps[i].0 = at as u32; cases.push((by.abs(), c)) }
        } } }
    }
    cases.sort_by_key(|c| c.0);
    all("near", most, |n| cases.get(n as usize).map(|c| c.1.clone()))
}
/// Looks at some of the cases that `every` and `others` leave out.
fn alike(seconds: u64, seed: u64) -> i32 {
    let start = Instant::now();
    let (n, bad) = (AtomicU64::new(0), AtomicU64::new(0));
    for others in [false, true] {
        let (all, left) = search::every(others, 1);
        println!("{} cases, {} more are left out", all.len(), left.len());
        let limit = start.elapsed().as_secs() + seconds / 2;
        std::thread::scope(|s| for t in 0..std::thread::available_parallelism().map_or(1, |n| n.get()) as u64 { let (all, left, n, bad) = (&all, &left, &n, &bad); s.spawn(move || { let mut d = search::Dice(seed << 8 | t); while start.elapsed().as_secs() < limit {
            let (i, case) = &left[d.roll(left.len() as u64) as usize];
            n.fetch_add(1, Ordering::Relaxed);
            if let Err(why) = search::alike(&all[*i], case) {
                // Every run must give the same. If this pair does not, that is another question than whether it was rightly left out.
                let again = search::alike(&all[*i], case).is_ok();
                if !again { bad.fetch_add(1, Ordering::Relaxed); }
                println!("{}: {why}\n           {}\n           {}", if again { "ONLY ONCE NOT ALIKE" } else { "NOT ALIKE" }, ron::to_string(&all[*i]).unwrap(), ron::to_string(case).unwrap())
            }
        } }); })
    }
    println!("{n:?} compared, {bad:?} differ");
    (bad.into_inner() > 0) as i32
}
fn twice(seconds: u64, seed: u64) -> i32 {
    let start = Instant::now();
    let cases = search::every(false, 0).0;
    all(&format!("twice-{seed}"), u32::MAX, |n| (start.elapsed().as_secs() < seconds).then(|| search::twice(&cases, (seed << 32) + n)))
}
/// Stops after `most` findings.
fn all(name: &str, most: u32, case: impl Fn(u64) -> Option<world::Case> + Sync) -> i32 {
    let (next, found) = (AtomicU64::new(0), Mutex::new(BTreeMap::<String, u32>::new()));
    std::thread::scope(|s| for _ in 0..std::thread::available_parallelism().map_or(1, |n| n.get()) { s.spawn(|| while found.lock().unwrap().values().sum::<u32>() < most {
        let Some(case) = case(next.fetch_add(1, Ordering::Relaxed)) else { return };
        let Err(e) = search::attempt(&case) else { continue };
        let kind = search::kind(&e).to_string();
        let n = { let mut f = found.lock().unwrap(); let n = f.entry(kind.clone()).or_default(); *n += 1; *n };
        if n > 2 { continue }
        let (case, e) = search::small(case, &e);
        let name = std::env::temp_dir().join(format!("whole-{name}-{kind}-{n}.ron")).display().to_string();
        std::fs::write(&name, ron::to_string(&case).unwrap()).unwrap();
        println!("{name}: {e}\n  {:?} seed {}", case.windows, case.seed);
        for (n, op) in &case.steps { println!("  {} {op:?}", if *n == u32::MAX { "quiet".into() } else { n.to_string() }) }
        println!("  {}", ron::to_string(&case).unwrap())
    }); });
    let found = found.into_inner().unwrap();
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()) as u64;
    println!("{} cases, {found:?}", next.load(Ordering::Relaxed).saturating_sub(threads));
    !found.is_empty() as i32
}
